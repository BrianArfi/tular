//! `tular blog ...` commands.
use super::{BlogCfg, Engine, LANGS, blog_prefix, export, gate, generate, plan, schedule, store};
use anyhow::{Context, Result, bail};
use clap::Subcommand;
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};
use tular_core::{Db, time};

#[derive(Subcommand, Debug)]
pub enum BlogCmd {
    /// Stock by language and status, spend, days of stock left, next scheduled titles.
    Status {
        #[arg(long)]
        json: bool,
        /// Exit with code 3 when a language has fewer days of stock than this.
        #[arg(long)]
        alert_days: Option<i64>,
    },
    /// Editorial plan through Claude (chunks of 30), deduplicated.
    Plan {
        #[arg(long)]
        lang: String,
        #[arg(long)]
        count: usize,
    },
    /// Write the planned posts: one Message Batch, or direct calls with --direct.
    Generate {
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        direct: bool,
        /// Poll the batch every 60 s and collect when it ends.
        #[arg(long)]
        wait: bool,
    },
    /// Fetch results of every open batch (safe to repeat).
    Collect,
    /// Lint, judge and fix drafted posts: ready or held.
    Gate {
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        /// Judge through a batch (half price, slower).
        #[arg(long)]
        batch: bool,
    },
    /// Give ready posts a publish slot, one per language per day.
    Schedule {
        #[arg(long)]
        lang: Option<String>,
        /// First day (YYYY-MM-DD, WIB). Default: the day after the last scheduled post, or tomorrow.
        #[arg(long)]
        start: Option<String>,
        /// Time of day in WIB.
        #[arg(long, default_value = "07:00")]
        time: String,
    },
    /// Write posts to one .md file each.
    Export {
        #[arg(long)]
        lang: String,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        dir: PathBuf,
    },
    /// Read .md files back (title, description, body, faq, tags of existing ids).
    Import {
        #[arg(long)]
        dir: PathBuf,
        #[arg(long)]
        status: Option<String>,
    },
    /// Take a post offline.
    Hold {
        id: String,
        #[arg(long)]
        reason: String,
    },
    /// Put a held post back to ready.
    Unhold {
        id: String,
        /// Also give it a new slot at the end of the schedule.
        #[arg(long)]
        reslot: bool,
    },
    /// Tell IndexNow about posts that went live in the last 26 hours.
    Ping,
    /// plan, generate (batch, wait), gate, schedule for one language or both.
    Run {
        #[arg(long)]
        lang: String,
        #[arg(long)]
        count: usize,
        #[arg(long)]
        start: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct StatusReport {
    pub counts: BTreeMap<String, BTreeMap<String, i64>>,
    pub spent_usd: f64,
    pub budget_usd: f64,
    pub last_scheduled: BTreeMap<String, Option<String>>,
    pub stock_days: BTreeMap<String, i64>,
    pub next: Vec<NextPost>,
    pub held: i64,
}

#[derive(Debug, Serialize)]
pub struct NextPost {
    pub lang: String,
    pub date: String,
    pub title: String,
}

pub async fn status(db: &Db, cfg: &BlogCfg, now: i64) -> Result<StatusReport> {
    let mut counts: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for l in LANGS {
        counts.entry(l.into()).or_default();
    }
    for r in store::counts(db).await? {
        counts.entry(r.lang).or_default().insert(r.status, r.n);
    }
    let mut last = BTreeMap::new();
    let mut stock = BTreeMap::new();
    for l in LANGS {
        last.insert(
            l.to_string(),
            store::last_publish_at(db, l)
                .await?
                .map(|t| schedule::wib_day(t).to_string()),
        );
        stock.insert(
            l.to_string(),
            store::upcoming(db, Some(l), now, 100_000).await?.len() as i64,
        );
    }
    let next = store::upcoming(db, None, now, 7)
        .await?
        .into_iter()
        .map(|p| NextPost {
            lang: p.lang.clone(),
            date: p
                .publish_at
                .map(|t| schedule::wib_day(t).to_string())
                .unwrap_or_default(),
            title: p.title,
        })
        .collect();
    let held = counts.values().filter_map(|m| m.get("held")).sum();
    Ok(StatusReport {
        counts,
        spent_usd: store::spent_total(db).await?,
        budget_usd: cfg.budget_usd,
        last_scheduled: last,
        stock_days: stock,
        next,
        held,
    })
}

fn print_status(r: &StatusReport) {
    println!(
        "{:<6}{:>9}{:>9}{:>7}{:>7}{:>8}{:>12}  last slot",
        "lang", "planned", "drafted", "ready", "held", "stock", ""
    );
    for (l, m) in &r.counts {
        let g = |s: &str| m.get(s).copied().unwrap_or(0);
        println!(
            "{:<6}{:>9}{:>9}{:>7}{:>7}{:>8}{:>12}  {}",
            l,
            g("planned"),
            g("drafted"),
            g("ready"),
            g("held"),
            r.stock_days.get(l).copied().unwrap_or(0),
            "days",
            r.last_scheduled
                .get(l)
                .cloned()
                .flatten()
                .unwrap_or_else(|| "-".into())
        );
    }
    println!("spent ${:.2} of ${:.2} budget", r.spent_usd, r.budget_usd);
    if r.next.is_empty() {
        println!("next 7: nothing scheduled");
    } else {
        println!("next 7:");
        for n in &r.next {
            println!("  {} [{}] {}", n.date, n.lang, n.title);
        }
    }
}

/// Take a post offline.
pub async fn hold_post(db: &Db, id: &str, reason: &str) -> Result<()> {
    let p = store::get(db, id)
        .await?
        .with_context(|| format!("no post {id}"))?;
    if reason.trim().is_empty() {
        bail!("a hold needs a reason");
    }
    store::set_status(db, &p.id, "held", Some(reason.trim()), None).await
}

/// Back to ready. A post with a past or empty slot is picked up by `blog schedule` (empty) or
/// goes live right away (past).
pub async fn unhold_post(db: &Db, id: &str, reslot: bool, now: i64) -> Result<()> {
    let p = store::get(db, id)
        .await?
        .with_context(|| format!("no post {id}"))?;
    if p.status != "held" {
        bail!("post {id} is {}, not held", p.status);
    }
    store::set_status(db, &p.id, "ready", None, None).await?;
    if reslot {
        store::set_publish_at(db, &p.id, None).await?;
        schedule::run(db, Some(&p.lang), None, "07:00", now).await?;
    }
    Ok(())
}

/// IndexNow ping for posts that became public in the last 26 hours. Never fails loudly.
pub async fn ping(db: &Db, cfg: &BlogCfg, base_url: &str, now: i64) -> Result<()> {
    let Some(key) = &cfg.indexnow_key else {
        println!("ping: TULAR_INDEXNOW_KEY is not set, nothing to do");
        return Ok(());
    };
    let posts = store::public_since(db, now, now - 26 * 3600).await?;
    if posts.is_empty() {
        println!("ping: no new posts in the last 26 hours");
        return Ok(());
    }
    let base = base_url.trim_end_matches('/');
    let host = base
        .split("://")
        .nth(1)
        .unwrap_or(base)
        .split('/')
        .next()
        .unwrap_or("")
        .to_string();
    let urls: Vec<String> = posts
        .iter()
        .map(|p| format!("{base}{}/{}", blog_prefix(&p.lang), p.slug))
        .collect();
    let body = serde_json::json!({"host": host, "key": key, "keyLocation": format!("{base}/{key}.txt"), "urlList": urls});
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            println!("ping: cannot build client: {e}");
            return Ok(());
        }
    };
    match client.post(&cfg.indexnow_url).json(&body).send().await {
        Ok(r) => println!(
            "ping: IndexNow answered {} for {} urls",
            r.status().as_u16(),
            urls.len()
        ),
        Err(e) => println!("ping: IndexNow request failed: {e}"),
    }
    Ok(())
}

/// The whole pipeline for the next batch. Resumable: stages already done are skipped.
pub async fn run_pipeline(
    eng: &Engine,
    lang: &str,
    count: usize,
    start: Option<&str>,
) -> Result<()> {
    let langs: Vec<&str> = match lang {
        "both" => LANGS.to_vec(),
        l => vec![super::check_lang(l)?],
    };
    let before = store::spent_total(&eng.db).await?;
    for l in &langs {
        let have = store::all_for_lang(&eng.db, l).await?.len();
        if have >= count {
            println!("plan {l}: already {have} of {count}, skipping");
        } else {
            let r = plan::run(eng, l, count - have).await?;
            println!(
                "plan {l}: +{} ({} dropped, {} calls)",
                r.inserted, r.dropped, r.chunks
            );
        }
    }
    for l in &langs {
        generate::submit(eng, Some(l), None).await?;
    }
    let g = generate::wait_and_collect(eng, eng.poll).await?;
    println!(
        "generate: {} drafted, {} held, {} requeued",
        g.drafted, g.held, g.requeued
    );
    for l in &langs {
        let r = gate::run(eng, Some(l), None, true).await?;
        println!(
            "gate {l}: {} ready, {} held, {} errors; voice rules {} compiled, {} skipped",
            r.ready,
            r.held,
            r.errors,
            r.rules_compiled,
            r.rules_skipped.len()
        );
    }
    for l in &langs {
        let s = schedule::run(&eng.db, Some(l), start, "07:00", time::now()).await?;
        println!(
            "schedule {l}: {} posts",
            s.per_lang.get(*l).copied().unwrap_or(0)
        );
    }
    let spent = store::spent_total(&eng.db).await? - before;
    println!(
        "cost of this run: ${spent:.2} (total spend ${:.2})",
        before + spent
    );
    Ok(())
}

/// Dispatch a blog command. Returns the process exit code.
pub async fn run(cmd: BlogCmd, db: Db, cfg: Option<BlogCfg>, base_url: &str) -> Result<i32> {
    let Some(cfg) = cfg else {
        bail!("blog disabled: set TULAR_BLOG_DIR to a data directory (see docs/BLOG.md)");
    };
    let now = time::now();
    match cmd {
        BlogCmd::Status { json, alert_days } => {
            let r = status(&db, &cfg, now).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                print_status(&r);
            }
            if let Some(n) = alert_days {
                let low: Vec<&String> = r
                    .stock_days
                    .iter()
                    .filter(|(_, d)| **d < n)
                    .map(|(l, _)| l)
                    .collect();
                if !low.is_empty() {
                    eprintln!("ALERT: fewer than {n} days of stock for {low:?}");
                    return Ok(3);
                }
            }
        }
        BlogCmd::Schedule {
            lang,
            start,
            time: t,
        } => {
            let r = schedule::run(&db, lang.as_deref(), start.as_deref(), &t, now).await?;
            if r.per_lang.is_empty() {
                println!("schedule: nothing to schedule");
            }
            for (l, n) in &r.per_lang {
                println!(
                    "schedule {l}: {n} posts, {} to {}",
                    r.first_day[l], r.last_day[l]
                );
            }
        }
        BlogCmd::Export { lang, status, dir } => {
            let n = export::export(&db, &lang, status.as_deref(), &dir).await?;
            println!("export: {n} files in {}", dir.display());
        }
        BlogCmd::Import { dir, status } => {
            let n = export::import(&db, &dir, status.as_deref()).await?;
            println!("import: {n} posts updated");
        }
        BlogCmd::Hold { id, reason } => {
            hold_post(&db, &id, &reason).await?;
            println!("held {id}");
        }
        BlogCmd::Unhold { id, reslot } => {
            unhold_post(&db, &id, reslot, now).await?;
            println!("{id} is ready again");
        }
        BlogCmd::Ping => ping(&db, &cfg, base_url, now).await?,
        other => {
            let eng = Engine::new(db, cfg, base_url)?;
            match other {
                BlogCmd::Plan { lang, count } => {
                    let r = plan::run(&eng, &lang, count).await?;
                    println!(
                        "plan: {} planned, {} dropped, {} calls",
                        r.inserted, r.dropped, r.chunks
                    );
                }
                BlogCmd::Generate {
                    lang,
                    limit,
                    direct,
                    wait,
                } => {
                    if direct {
                        let r = generate::direct(&eng, lang.as_deref(), limit).await?;
                        println!(
                            "generate: {} drafted, {} held, {} requeued",
                            r.drafted, r.held, r.requeued
                        );
                    } else {
                        generate::submit(&eng, lang.as_deref(), limit).await?;
                        if wait {
                            let r = generate::wait_and_collect(&eng, eng.poll).await?;
                            println!(
                                "generate: {} drafted, {} held, {} requeued",
                                r.drafted, r.held, r.requeued
                            );
                        } else {
                            println!(
                                "generate: submitted; run `tular blog collect` when the batch has ended"
                            );
                        }
                    }
                }
                BlogCmd::Collect => {
                    let r = generate::collect(&eng).await?;
                    println!(
                        "collect: {} drafted, {} held, {} requeued, {} batches still running",
                        r.drafted, r.held, r.requeued, r.pending_batches
                    );
                }
                BlogCmd::Gate { lang, limit, batch } => {
                    let r = gate::run(&eng, lang.as_deref(), limit, batch).await?;
                    println!(
                        "gate: {} ready, {} held, {} errors",
                        r.ready, r.held, r.errors
                    );
                    println!(
                        "gate: voice rules {} compiled, {} skipped",
                        r.rules_compiled,
                        r.rules_skipped.len()
                    );
                    for (id, why) in &r.rules_skipped {
                        println!("gate: skipped rule {id}: {why}");
                    }
                }
                BlogCmd::Run { lang, count, start } => {
                    run_pipeline(&eng, &lang, count, start.as_deref()).await?
                }
                _ => {}
            }
        }
    }
    Ok(0)
}
