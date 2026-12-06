//! `blog plan`: editorial plan from Claude, in chunks of 30, deduplicated in code too.
use super::{
    Engine, Meter,
    claude::{Outcome, parse_json, request_body},
    estimate, prompts,
    store::{self, PlanItem},
};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub const CHUNK: usize = 30;

#[derive(Debug, Deserialize)]
struct RawItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    primary_keyword: String,
    #[serde(default)]
    secondary_keywords: Vec<String>,
    #[serde(default)]
    pillar: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    intent: String,
    #[serde(default)]
    angle: String,
    #[serde(default)]
    outline: Vec<String>,
    #[serde(default)]
    link_slugs: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawPlan {
    items: Vec<RawItem>,
}

/// Lowercase ascii, hyphens, at most 70 characters (cut on a hyphen when possible).
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = true;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if out.len() > 70 {
        out.truncate(70);
        if let Some(i) = out.rfind('-')
            && i > 40
        {
            out.truncate(i);
        }
        out = out.trim_matches('-').to_string();
    }
    out
}

#[derive(Debug, Default)]
pub struct PlanReport {
    pub inserted: usize,
    pub dropped: usize,
    pub chunks: usize,
}

/// Split `n` over pillars in proportion to `weights` (largest remainder).
pub fn split_quota(n: usize, weights: &[f64]) -> Vec<usize> {
    let total: f64 = weights.iter().sum();
    if weights.is_empty() {
        return vec![];
    }
    if total <= 0.0 {
        let mut v = vec![0; weights.len()];
        v[0] = n;
        return v;
    }
    let raw: Vec<f64> = weights.iter().map(|w| w / total * n as f64).collect();
    let mut q: Vec<usize> = raw.iter().map(|r| r.floor() as usize).collect();
    let mut rest = n - q.iter().sum::<usize>();
    let mut order: Vec<usize> = (0..raw.len()).collect();
    order.sort_by(|a, b| (raw[*b] - raw[*b].floor()).total_cmp(&(raw[*a] - raw[*a].floor())));
    for i in order {
        if rest == 0 {
            break;
        }
        q[i] += 1;
        rest -= 1;
    }
    q
}

pub async fn run(eng: &Engine, lang: &str, count: usize) -> Result<PlanReport> {
    let lang = super::check_lang(lang)?;
    if count == 0 {
        return Ok(PlanReport::default());
    }
    let prices = eng.prices()?;
    let chunks_needed = count.div_ceil(CHUNK);
    eng.ensure_budget(
        estimate::plan_chunk(&prices) * chunks_needed as f64,
        &format!("planning {count} {lang} posts"),
    )
    .await?;

    let pillars = prompts::pillars(eng.data.strategy(lang));
    let pillar_names: Vec<String> = pillars.iter().map(|p| p.name.clone()).collect();
    let existing = store::all_for_lang(&eng.db, lang).await?;
    let goal = existing.len() + count;
    let target = |name: &str| -> i64 {
        pillars
            .iter()
            .find(|p| p.name == name)
            .map(|p| (p.share / 100.0 * goal as f64).round() as i64)
            .unwrap_or(goal as i64)
    };
    let cap_slack = ((goal as f64) * 0.1).ceil() as i64;

    let mut slugs: HashSet<String> = existing.iter().map(|p| p.slug.clone()).collect();
    let mut keywords: HashSet<String> = existing
        .iter()
        .map(|p| p.primary_keyword.trim().to_lowercase())
        .collect();
    let mut have: HashMap<String, i64> = HashMap::new();
    for p in &existing {
        *have.entry(p.pillar.clone()).or_default() += 1;
    }
    let mut listing: Vec<(String, String)> = existing
        .iter()
        .map(|p| (p.slug.clone(), p.primary_keyword.clone()))
        .collect();

    let meter = Meter::default();
    let system = prompts::plan_system(&eng.data, lang);
    let schema = prompts::plan_schema(&pillar_names);
    let mut rep = PlanReport::default();
    let max_calls = chunks_needed + chunks_needed.div_ceil(2) + 1;
    let mut result: Result<()> = Ok(());

    'outer: for _ in 0..max_calls {
        if rep.inserted >= count {
            break;
        }
        let n = CHUNK.min(count - rep.inserted);
        let deficits: Vec<f64> = pillars
            .iter()
            .map(|p| (target(&p.name) - have.get(&p.name).copied().unwrap_or(0)).max(0) as f64)
            .collect();
        let quotas = if pillars.is_empty() {
            vec![]
        } else {
            let weights: Vec<f64> = if deficits.iter().sum::<f64>() > 0.0 {
                deficits.clone()
            } else {
                pillars.iter().map(|p| p.share).collect()
            };
            split_quota(n, &weights)
        };
        let named: Vec<(String, i64)> = pillars
            .iter()
            .zip(&quotas)
            .map(|(p, q)| (p.name.clone(), *q as i64))
            .collect();
        let user = prompts::plan_user(lang, n, &named, &listing);
        let body = request_body(&eng.cfg.model, &system, &user, &schema, 32_000);
        let mut parsed: Option<RawPlan> = None;
        for attempt in 0..2 {
            match eng.direct(&meter, body.clone()).await {
                Ok(Outcome::Ok { text, .. }) => match parse_json::<RawPlan>(&text) {
                    Ok(p) => {
                        parsed = Some(p);
                        break;
                    }
                    Err(e) if attempt == 1 => {
                        result = Err(e);
                        break 'outer;
                    }
                    Err(_) => {}
                },
                Ok(Outcome::MaxTokens { .. }) if attempt == 0 => {}
                Ok(Outcome::MaxTokens { .. }) => {
                    result = Err(anyhow::anyhow!("plan call hit max_tokens twice"));
                    break 'outer;
                }
                Ok(Outcome::Refusal { category, .. }) => {
                    result = Err(anyhow::anyhow!("plan call refused ({category})"));
                    break 'outer;
                }
                Ok(Outcome::Other { reason, .. }) => {
                    result = Err(anyhow::anyhow!("plan call: {reason}"));
                    break 'outer;
                }
                Err(e) => {
                    result = Err(e);
                    break 'outer;
                }
            }
        }
        let Some(plan) = parsed else { continue };
        rep.chunks += 1;

        // first pass: validate and dedupe
        let mut accepted: Vec<PlanItem> = Vec::new();
        let mut chunk_slugs: HashSet<String> = HashSet::new();
        for it in plan.items {
            let title = it.title.trim().to_string();
            let slug = slugify(if it.slug.trim().is_empty() {
                &title
            } else {
                &it.slug
            });
            let kw = it.primary_keyword.trim().to_string();
            let outline: Vec<String> = it
                .outline
                .into_iter()
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty())
                .take(7)
                .collect();
            if title.is_empty()
                || slug.is_empty()
                || kw.is_empty()
                || outline.len() < 4
                || it.angle.trim().is_empty()
            {
                rep.dropped += 1;
                continue;
            }
            if slugs.contains(&slug)
                || chunk_slugs.contains(&slug)
                || keywords.contains(&kw.to_lowercase())
            {
                rep.dropped += 1;
                continue;
            }
            let pillar = pillars
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(it.pillar.trim()))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| {
                    pillars
                        .iter()
                        .max_by_key(|p| target(&p.name) - have.get(&p.name).copied().unwrap_or(0))
                        .map(|p| p.name.clone())
                        .unwrap_or_default()
                });
            if !pillars.is_empty()
                && have.get(&pillar).copied().unwrap_or(0) + 1 > target(&pillar) + cap_slack
            {
                rep.dropped += 1;
                continue;
            }
            *have.entry(pillar.clone()).or_default() += 1;
            keywords.insert(kw.to_lowercase());
            chunk_slugs.insert(slug.clone());
            accepted.push(PlanItem {
                title,
                slug,
                primary_keyword: kw,
                secondary_keywords: it
                    .secondary_keywords
                    .into_iter()
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
                    .take(8)
                    .collect(),
                pillar,
                kind: if prompts::KINDS.contains(&it.kind.as_str()) {
                    it.kind
                } else {
                    "guide".into()
                },
                intent: if prompts::INTENTS.contains(&it.intent.as_str()) {
                    it.intent
                } else {
                    "informational".into()
                },
                angle: it.angle.trim().to_string(),
                outline,
                link_slugs: it.link_slugs,
            });
            if rep.inserted + accepted.len() >= count {
                break;
            }
        }
        // second pass: links only to slugs that exist, then insert
        let known: HashSet<String> = slugs.union(&chunk_slugs).cloned().collect();
        for mut it in accepted {
            it.link_slugs.retain(|s| known.contains(s) && *s != it.slug);
            it.link_slugs.dedup();
            it.link_slugs.truncate(3);
            if store::insert_planned(&eng.db, lang, &it).await?.is_some() {
                slugs.insert(it.slug.clone());
                listing.push((it.slug.clone(), it.primary_keyword.clone()));
                rep.inserted += 1;
            } else {
                rep.dropped += 1;
            }
        }
    }
    let err = result.as_ref().err().map(|e| format!("{e:#}"));
    eng.record_direct("plan", Some(lang), &meter, err.as_deref())
        .await?;
    result.context("planning stopped early")?;
    if rep.inserted < count {
        bail!(
            "planned only {} of {count} {lang} posts after {} calls ({} dropped as duplicates or invalid); run plan again",
            rep.inserted,
            rep.chunks,
            rep.dropped
        );
    }
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(
            slugify("Cara Bikin Promo: 100 Pembeli Pertama!"),
            "cara-bikin-promo-100-pembeli-pertama"
        );
        assert_eq!(slugify("  --Hello__World--  "), "hello-world");
        assert!(slugify(&"kata-".repeat(30)).len() <= 70);
        assert_eq!(slugify("Über"), "ber");
    }

    #[test]
    fn quotas_sum_to_n() {
        let q = split_quota(30, &[25.0, 25.0, 20.0, 15.0, 15.0]);
        assert_eq!(q.iter().sum::<usize>(), 30);
        assert_eq!(q, vec![8, 8, 6, 4, 4]);
        assert_eq!(split_quota(7, &[0.0, 0.0]), vec![7, 0]);
    }
}
