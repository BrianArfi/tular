//! `blog schedule`: one post per language per day at a fixed WIB time, pillars interleaved.
use super::{WIB_OFFSET_HOURS, store};
use anyhow::{Context, Result, bail};
use jiff::{Span, Timestamp, civil::Date, tz::TimeZone};
use std::collections::HashMap;
use tular_core::Db;

fn wib() -> TimeZone {
    TimeZone::fixed(jiff::tz::offset(WIB_OFFSET_HOURS))
}

/// Calendar day in WIB of a unix timestamp.
pub fn wib_day(ts: i64) -> Date {
    let t = Timestamp::from_second(ts).unwrap_or(Timestamp::UNIX_EPOCH);
    wib().to_datetime(t).date()
}

pub fn parse_time(s: &str) -> Result<(i8, i8)> {
    let (h, m) = s
        .trim()
        .split_once(':')
        .context("--time must look like 07:00")?;
    let (h, m): (i8, i8) = (
        h.parse().context("bad hour")?,
        m.parse().context("bad minute")?,
    );
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        bail!("--time out of range");
    }
    Ok((h, m))
}

/// Unix seconds of `day` at `h:m` WIB.
pub fn slot_ts(day: Date, h: i8, m: i8) -> Result<i64> {
    Ok(wib().to_timestamp(day.at(h, m, 0, 0))?.as_second())
}

/// Order `(id, pillar)` items so neighbours differ in pillar when possible: always take from the
/// pillar with the most items left that is not the previous one.
pub fn interleave(prev: Option<&str>, items: Vec<(String, String)>) -> Vec<String> {
    let mut queues: Vec<(String, std::collections::VecDeque<String>)> = Vec::new();
    for (id, pillar) in items {
        match queues.iter_mut().find(|(p, _)| *p == pillar) {
            Some((_, q)) => q.push_back(id),
            None => queues.push((pillar, std::collections::VecDeque::from([id]))),
        }
    }
    let mut out = Vec::new();
    let mut prev = prev.map(str::to_string);
    loop {
        let mut best: Option<usize> = None;
        for (i, (p, q)) in queues.iter().enumerate() {
            if q.is_empty() {
                continue;
            }
            let better = |b: usize| q.len() > queues[b].1.len();
            let same = prev.as_deref() == Some(p.as_str());
            match best {
                None => best = Some(i),
                Some(b) => {
                    let b_same = prev.as_deref() == Some(queues[b].0.as_str());
                    if (b_same && !same) || (b_same == same && better(b)) {
                        best = Some(i);
                    }
                }
            }
        }
        let Some(i) = best else { break };
        if let Some(id) = queues[i].1.pop_front() {
            out.push(id);
        }
        prev = Some(queues[i].0.clone());
    }
    out
}

#[derive(Debug, Default)]
pub struct Scheduled {
    pub per_lang: HashMap<String, usize>,
    pub first_day: HashMap<String, Date>,
    pub last_day: HashMap<String, Date>,
}

pub async fn run(
    db: &Db,
    lang: Option<&str>,
    start: Option<&str>,
    time: &str,
    now: i64,
) -> Result<Scheduled> {
    let (h, m) = parse_time(time)?;
    let start: Option<Date> = match start {
        Some(s) => Some(
            s.trim()
                .parse()
                .with_context(|| format!("--start must be YYYY-MM-DD, got {s}"))?,
        ),
        None => None,
    };
    let langs: Vec<&str> = match lang {
        Some(l) => vec![super::check_lang(l)?],
        None => super::LANGS.to_vec(),
    };
    let tomorrow = wib_day(now).tomorrow().context("date overflow")?;
    let mut rep = Scheduled::default();
    for l in langs {
        let pending: Vec<store::Post> = sqlx::query_as(
            "SELECT * FROM blog_posts WHERE lang=? AND status='ready' AND publish_at IS NULL ORDER BY created_at, id",
        )
        .bind(l)
        .fetch_all(&db.read)
        .await?;
        if pending.is_empty() {
            continue;
        }
        let last = store::last_publish_at(db, l).await?;
        let after_last = match last {
            Some(t) => Some(wib_day(t).tomorrow().context("date overflow")?),
            None => None,
        };
        let mut day = match (start, after_last) {
            (Some(s), Some(a)) => s.max(a),
            (Some(s), None) => s,
            (None, Some(a)) => a.max(tomorrow),
            (None, None) => tomorrow,
        };
        let prev_pillar: Option<String> = match last {
            Some(t) => sqlx::query_scalar("SELECT pillar FROM blog_posts WHERE lang=? AND status='ready' AND publish_at=? LIMIT 1")
                .bind(l)
                .bind(t)
                .fetch_optional(&db.read)
                .await?,
            None => None,
        };
        let by_id: HashMap<&str, &store::Post> =
            pending.iter().map(|p| (p.id.as_str(), p)).collect();
        let order = interleave(
            prev_pillar.as_deref(),
            pending
                .iter()
                .map(|p| (p.id.clone(), p.pillar.clone()))
                .collect(),
        );
        let first = day;
        for id in &order {
            if by_id.contains_key(id.as_str()) {
                store::set_publish_at(db, id, Some(slot_ts(day, h, m)?)).await?;
            }
            rep.last_day.insert(l.to_string(), day);
            day = day.checked_add(Span::new().days(1))?;
        }
        rep.per_lang.insert(l.to_string(), order.len());
        rep.first_day.insert(l.to_string(), first);
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wib_slot_is_utc_minus_seven() {
        let d: Date = "2026-12-07".parse().unwrap();
        let t = slot_ts(d, 7, 0).unwrap();
        // 07:00 WIB = 00:00 UTC
        assert_eq!(tular_core::time::to_rfc3339(t), "2026-12-07T00:00:00Z");
        let t = slot_ts(d, 5, 30).unwrap();
        assert_eq!(tular_core::time::to_rfc3339(t), "2026-12-06T22:30:00Z");
        // 18:00 UTC on the 6th is already the 7th in WIB
        let u = tular_core::time::parse_rfc3339("2026-12-06T18:00:00Z").unwrap();
        assert_eq!(wib_day(u).to_string(), "2026-12-07");
        assert!(parse_time("25:00").is_err());
        assert_eq!(parse_time("07:05").unwrap(), (7, 5));
    }

    #[test]
    fn interleave_avoids_neighbours() {
        let items: Vec<(String, String)> = [
            ("1", "a"),
            ("2", "a"),
            ("3", "a"),
            ("4", "b"),
            ("5", "b"),
            ("6", "c"),
        ]
        .into_iter()
        .map(|(i, p)| (i.to_string(), p.to_string()))
        .collect();
        let pillar = |id: &str| items.iter().find(|x| x.0 == id).unwrap().1.clone();
        let out = interleave(None, items.clone());
        assert_eq!(out.len(), 6);
        for w in out.windows(2) {
            assert_ne!(pillar(&w[0]), pillar(&w[1]), "{out:?}");
        }
        // previous day's pillar is respected too
        let out = interleave(Some("a"), items.clone());
        assert_ne!(pillar(&out[0]), "a");
        // a single pillar still schedules everything
        let one: Vec<(String, String)> = (0..3).map(|i| (i.to_string(), "x".into())).collect();
        assert_eq!(interleave(Some("x"), one).len(), 3);
    }
}
