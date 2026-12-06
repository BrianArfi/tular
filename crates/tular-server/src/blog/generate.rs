//! `blog generate` and `blog collect`: articles through one Message Batch (or direct calls).
use super::{
    Engine, Meter,
    claude::{Outcome, SysBlock, Usage, cost_usd, parse_json, request_body},
    estimate, prompts,
    store::{self, Draft, Faq, Post},
};
use anyhow::{Result, bail};
use futures::{StreamExt, stream};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

pub const ARTICLE_MAX_TOKENS: u32 = 16_000;
pub const DIRECT_CONCURRENCY: usize = 4;

#[derive(Debug, Deserialize)]
pub struct GenOut {
    pub title: String,
    pub meta_description: String,
    pub body_md: String,
    #[serde(default)]
    pub faq: Vec<Faq>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct GenReport {
    pub submitted: usize,
    pub drafted: usize,
    pub held: usize,
    pub requeued: usize,
    pub pending_batches: usize,
}

pub async fn link_catalogue(eng: &Engine, lang: &str) -> Result<Vec<(String, String)>> {
    Ok(store::all_for_lang(&eng.db, lang)
        .await?
        .into_iter()
        .filter(|p| p.status != "held")
        .map(|p| (p.slug, p.title))
        .collect())
}

pub fn article_request(eng: &Engine, system: &[SysBlock], p: &Post, notes: Option<&str>) -> Value {
    request_body(
        &eng.cfg.model,
        system,
        &prompts::gen_user(p, notes),
        &prompts::gen_schema(),
        ARTICLE_MAX_TOKENS,
    )
}

enum Applied {
    Drafted,
    Held,
    Requeued,
}

/// Store one model result. Failures put the post back in the queue; the second `max_tokens`
/// and the third failure of any kind hold it.
async fn apply(
    eng: &Engine,
    p: &Post,
    res: std::result::Result<Outcome, String>,
) -> Result<Applied> {
    let retry = |reason: String, hold_after: i64| async move {
        store::release(&eng.db, &p.id, hold_after, &reason).await?;
        let after = store::get(&eng.db, &p.id).await?;
        Ok::<_, anyhow::Error>(if after.is_some_and(|a| a.status == "held") {
            Applied::Held
        } else {
            Applied::Requeued
        })
    };
    match res {
        Ok(Outcome::Ok { text, .. }) => match parse_json::<GenOut>(&text) {
            Ok(g) => {
                let tags: Vec<String> = g
                    .tags
                    .iter()
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
                store::save_draft(
                    &eng.db,
                    &p.id,
                    &Draft {
                        title: g.title.trim(),
                        description: g.meta_description.trim(),
                        body_md: g.body_md.trim(),
                        faq: &g.faq,
                        tags: &tags,
                        model: &eng.cfg.model,
                    },
                    "drafted",
                )
                .await?;
                Ok(Applied::Drafted)
            }
            Err(e) => retry(format!("bad output: {e}"), 3).await,
        },
        Ok(Outcome::Refusal { category, .. }) => {
            store::set_status(
                &eng.db,
                &p.id,
                "held",
                Some(&format!("refusal: {category}")),
                None,
            )
            .await?;
            Ok(Applied::Held)
        }
        Ok(Outcome::MaxTokens { .. }) => retry("max_tokens".into(), 2).await,
        Ok(Outcome::Other { reason, .. }) => retry(reason, 3).await,
        Err(e) => retry(e, 3).await,
    }
}

/// Submit one batch per language for the free planned posts. Returns the run ids.
pub async fn submit(eng: &Engine, lang: Option<&str>, limit: Option<usize>) -> Result<Vec<String>> {
    let prices = eng.prices()?;
    let langs: Vec<&str> = match lang {
        Some(l) => vec![super::check_lang(l)?],
        None => super::LANGS.to_vec(),
    };
    let mut work: Vec<(&str, Vec<Post>)> = Vec::new();
    let mut total = 0usize;
    for l in langs {
        let mut posts = store::free_planned(&eng.db, Some(l), limit.map(|n| n as i64)).await?;
        if let Some(n) = limit {
            posts.truncate(n.saturating_sub(total));
        }
        total += posts.len();
        if !posts.is_empty() {
            work.push((l, posts));
        }
    }
    if total == 0 {
        println!("generate: nothing planned");
        return Ok(vec![]);
    }
    eng.ensure_budget(
        estimate::article(&prices, true) * total as f64,
        &format!("batch of {total} articles"),
    )
    .await?;
    let mut runs = Vec::new();
    for (l, posts) in work {
        let others = link_catalogue(eng, l).await?;
        let system = prompts::gen_system(&eng.data, l, &others);
        let items: Vec<(String, Value)> = posts
            .iter()
            .map(|p| (p.id.clone(), article_request(eng, &system, p, None)))
            .collect();
        let info = eng.claude()?.batch_create(items).await?;
        let run = store::new_run(
            &eng.db,
            "generate",
            Some(l),
            Some(&info.id),
            "submitted",
            posts.len() as i64,
        )
        .await?;
        let ids: Vec<String> = posts.iter().map(|p| p.id.clone()).collect();
        store::claim_for_run(&eng.db, &ids, &run).await?;
        println!(
            "generate: submitted batch {} for {} {l} posts (run {run})",
            info.id,
            posts.len()
        );
        runs.push(run);
    }
    Ok(runs)
}

/// Fetch results of every open batch run. Safe to run twice.
pub async fn collect(eng: &Engine) -> Result<GenReport> {
    let mut rep = GenReport::default();
    let prices = eng.prices()?;
    for run in store::open_batch_runs(&eng.db).await? {
        let Some(batch_id) = run.batch_id.clone() else {
            continue;
        };
        let info = eng.claude()?.batch_get(&batch_id).await?;
        if info.processing_status != "ended" {
            rep.pending_batches += 1;
            println!("collect: batch {batch_id} is {}", info.processing_status);
            continue;
        }
        let Some(url) = info.results_url else {
            sqlx::query("UPDATE blog_posts SET run_id = NULL WHERE run_id = ?")
                .bind(&run.id)
                .execute(&eng.db.write)
                .await?;
            store::finish_run(
                &eng.db,
                &run.id,
                "failed",
                &Usage::default(),
                0.0,
                run.request_count,
                Some("batch ended without results_url"),
            )
            .await?;
            bail!("batch {batch_id} ended without a results_url");
        };
        let results = eng.claude()?.batch_results(&url).await?;
        let owned: HashMap<String, Post> =
            sqlx::query_as::<_, Post>("SELECT * FROM blog_posts WHERE run_id = ?")
                .bind(&run.id)
                .fetch_all(&eng.db.read)
                .await?
                .into_iter()
                .map(|p| (p.id.clone(), p))
                .collect();
        let mut usage = Usage::default();
        let mut seen = std::collections::HashSet::new();
        for r in results {
            if let Ok(o) = &r.result {
                usage.add(&o.usage());
            }
            let Some(p) = owned.get(&r.custom_id) else {
                continue;
            };
            seen.insert(r.custom_id.clone());
            match apply(eng, p, r.result).await? {
                Applied::Drafted => rep.drafted += 1,
                Applied::Held => rep.held += 1,
                Applied::Requeued => rep.requeued += 1,
            }
        }
        // posts the batch never reported on go back to the queue
        for (id, p) in &owned {
            if !seen.contains(id) {
                let _ = apply(eng, p, Err("missing from batch results".into())).await?;
                rep.requeued += 1;
            }
        }
        let cost = cost_usd(&prices, &usage, true);
        store::finish_run(
            &eng.db,
            &run.id,
            "collected",
            &usage,
            cost,
            run.request_count,
            None,
        )
        .await?;
        println!("collect: batch {batch_id} done, ${cost:.2}");
    }
    Ok(rep)
}

/// Poll every `poll` until no batch is open, collecting as they end.
pub async fn wait_and_collect(eng: &Engine, poll: Duration) -> Result<GenReport> {
    let mut total = GenReport::default();
    loop {
        let r = collect(eng).await?;
        total.drafted += r.drafted;
        total.held += r.held;
        total.requeued += r.requeued;
        if r.pending_batches == 0 {
            return Ok(total);
        }
        tokio::time::sleep(poll).await;
    }
}

/// Direct (non-batch) generation, four at a time.
pub async fn direct(eng: &Engine, lang: Option<&str>, limit: Option<usize>) -> Result<GenReport> {
    let prices = eng.prices()?;
    let langs: Vec<&str> = match lang {
        Some(l) => vec![super::check_lang(l)?],
        None => super::LANGS.to_vec(),
    };
    let mut rep = GenReport::default();
    let mut remaining = limit.unwrap_or(usize::MAX);
    for l in langs {
        let mut posts = store::free_planned(&eng.db, Some(l), None).await?;
        posts.truncate(remaining);
        if posts.is_empty() {
            continue;
        }
        remaining -= posts.len();
        eng.ensure_budget(
            estimate::article(&prices, false) * posts.len() as f64,
            &format!("{} direct {l} articles", posts.len()),
        )
        .await?;
        let others = link_catalogue(eng, l).await?;
        let system = prompts::gen_system(&eng.data, l, &others);
        let meter = Meter::default();
        let results: Vec<Result<Applied>> = stream::iter(posts)
            .map(|p| {
                let (system, meter) = (&system, &meter);
                async move {
                    let mut last: std::result::Result<Outcome, String> = Err("no attempt".into());
                    for _ in 0..2 {
                        last = eng
                            .direct(meter, article_request(eng, system, &p, None))
                            .await
                            .map_err(|e| format!("{e:#}"));
                        if !matches!(last, Ok(Outcome::MaxTokens { .. })) {
                            break;
                        }
                    }
                    if matches!(last, Ok(Outcome::MaxTokens { .. })) {
                        store::set_status(&eng.db, &p.id, "held", Some("max_tokens twice"), None)
                            .await?;
                        return Ok(Applied::Held);
                    }
                    apply(eng, &p, last).await
                }
            })
            .buffer_unordered(DIRECT_CONCURRENCY)
            .collect()
            .await;
        for r in results {
            match r? {
                Applied::Drafted => rep.drafted += 1,
                Applied::Held => rep.held += 1,
                Applied::Requeued => rep.requeued += 1,
            }
        }
        eng.record_direct("generate", Some(l), &meter, None).await?;
    }
    Ok(rep)
}
