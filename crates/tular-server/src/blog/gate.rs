//! `blog gate`: deterministic lint, then a Claude judge, then a bounded fix loop.
//! Pass = no lint block and a clean judge. Drafted -> ready, or held with a reason.
use super::{
    Engine, Meter,
    claude::{Outcome, SysBlock, cost_usd, parse_json, request_body},
    estimate, generate,
    lint::{self, LintCtx, LintReport, VoiceRules},
    prompts,
    store::{self, Draft, Post},
};
use anyhow::{Context, Result};
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Calque {
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub english: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub fix: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Issue {
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub fix: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Risk {
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Judge {
    #[serde(default)]
    pub natural: Option<bool>,
    #[serde(default)]
    pub score: i64,
    #[serde(default)]
    pub calques: Vec<Calque>,
    #[serde(default)]
    pub issues: Vec<Issue>,
    #[serde(default)]
    pub factual_risks: Vec<Risk>,
}

/// The pass rule from the design: ID needs natural, score >= 4, no calques, no factual risks;
/// EN needs score >= 4 and no factual risks. Both need a clean lint.
pub fn passes(lang: &str, lint: &LintReport, j: &Judge) -> bool {
    lint.ok()
        && j.score >= 4
        && j.factual_risks.is_empty()
        && (lang == "en" || (j.natural == Some(true) && j.calques.is_empty()))
}

/// Replace each quoted passage with its fix, only when the quote occurs exactly once.
/// Returns how many replacements were made.
pub fn surgical(p: &mut Post, j: &Judge) -> usize {
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for c in &j.calques {
        pairs.push((&c.quote, &c.fix));
    }
    for i in &j.issues {
        pairs.push((&i.quote, &i.fix));
    }
    let mut n = 0;
    let mut faq = p.faq();
    for (q, f) in pairs {
        if q.is_empty() || f.is_empty() || q == f {
            continue;
        }
        if p.body_md.matches(q).count() == 1 {
            p.body_md = p.body_md.replacen(q, f, 1);
            n += 1;
        } else if p.body_md.matches(q).count() == 0 {
            let in_desc = p.description.matches(q).count();
            let in_title = p.title.matches(q).count();
            let in_faq: usize = faq
                .iter()
                .map(|x| x.a.matches(q).count() + x.q.matches(q).count())
                .sum();
            if in_desc == 1 && in_title == 0 && in_faq == 0 {
                p.description = p.description.replacen(q, f, 1);
                n += 1;
            } else if in_title == 1 && in_desc == 0 && in_faq == 0 {
                p.title = p.title.replacen(q, f, 1);
                n += 1;
            } else if in_faq == 1 && in_desc == 0 && in_title == 0 {
                for x in faq.iter_mut() {
                    if x.a.matches(q).count() == 1 {
                        x.a = x.a.replacen(q, f, 1);
                    } else if x.q.matches(q).count() == 1 {
                        x.q = x.q.replacen(q, f, 1);
                    }
                }
                n += 1;
            }
        }
    }
    p.faq_json = store::js(&faq);
    n
}

fn notes(lint: &LintReport, j: &Judge) -> String {
    let mut s = String::new();
    for b in &lint.blocks {
        s.push_str(&format!("- Lint: {b}\n"));
    }
    for c in &j.calques {
        s.push_str(&format!(
            "- Calque: \"{}\" (English: {}; meaning: {}); say it like: {}\n",
            c.quote, c.english, c.intent, c.fix
        ));
    }
    for i in &j.issues {
        s.push_str(&format!(
            "- Issue: \"{}\": {} (fix: {})\n",
            i.quote, i.why, i.fix
        ));
    }
    for r in &j.factual_risks {
        s.push_str(&format!("- Factual risk: \"{}\": {}\n", r.quote, r.why));
    }
    if j.score < 4 {
        s.push_str(&format!(
            "- Overall score was {} of 5; make it read cleaner and more natural.\n",
            j.score
        ));
    }
    s
}

fn hold_reason(lint: &LintReport, j: &Judge) -> String {
    let mut parts: Vec<String> = lint
        .blocks
        .iter()
        .take(3)
        .map(|b| format!("lint: {b}"))
        .collect();
    parts.push(format!("judge score {}", j.score));
    if j.natural == Some(false) {
        parts.push("not natural".into());
    }
    if !j.calques.is_empty() {
        parts.push(format!("{} calques", j.calques.len()));
    }
    if !j.factual_risks.is_empty() {
        parts.push(format!("{} factual risks", j.factual_risks.len()));
    }
    parts.join("; ")
}

struct Env<'a> {
    lang: &'a str,
    voice: Option<VoiceRules>,
    linkable: HashSet<String>,
    allowed: Vec<&'static str>,
    judge_sys: Vec<SysBlock>,
    gen_sys: Vec<SysBlock>,
}

impl Env<'_> {
    fn lint(&self, eng: &Engine, p: &Post) -> LintReport {
        lint::lint_post(
            p,
            &LintCtx {
                lang: self.lang,
                base_url: &eng.base_url,
                allowed_urls: &self.allowed,
                linkable_slugs: &self.linkable,
                competitors: &eng.data.competitors,
                voice: self.voice.as_ref(),
            },
        )
    }
}

fn judge_request(eng: &Engine, env: &Env<'_>, p: &Post) -> Value {
    request_body(
        &eng.cfg.model,
        &env.judge_sys,
        &prompts::judge_user(p),
        &prompts::judge_schema(env.lang),
        8_000,
    )
}

fn parse_judge(o: Outcome) -> Result<Judge> {
    match o {
        Outcome::Ok { text, .. } => parse_json::<Judge>(&text),
        Outcome::Refusal { category, .. } => anyhow::bail!("judge refused ({category})"),
        Outcome::MaxTokens { .. } => anyhow::bail!("judge hit max_tokens"),
        Outcome::Other { reason, .. } => anyhow::bail!("judge: {reason}"),
    }
}

async fn judge_direct(eng: &Engine, meter: &Meter, env: &Env<'_>, p: &Post) -> Result<Judge> {
    parse_judge(eng.direct(meter, judge_request(eng, env, p)).await?)
}

/// Submit a batch, poll until it ends, return results by custom id. Records a `blog_runs` row.
pub async fn run_batch(
    eng: &Engine,
    kind: &str,
    lang: &str,
    items: Vec<(String, Value)>,
) -> Result<HashMap<String, std::result::Result<Outcome, String>>> {
    let n = items.len() as i64;
    let info = eng.claude()?.batch_create(items).await?;
    let run = store::new_run(&eng.db, kind, Some(lang), Some(&info.id), "submitted", n).await?;
    let mut cur = info;
    while cur.processing_status != "ended" {
        tokio::time::sleep(eng.poll).await;
        cur = eng.claude()?.batch_get(&cur.id).await?;
    }
    let url = cur
        .results_url
        .clone()
        .context("batch ended without results_url")?;
    let results = eng.claude()?.batch_results(&url).await?;
    let mut usage = super::claude::Usage::default();
    let mut out = HashMap::new();
    for r in results {
        if let Ok(o) = &r.result {
            usage.add(&o.usage());
        }
        out.insert(r.custom_id, r.result);
    }
    let cost = cost_usd(&eng.prices()?, &usage, true);
    store::finish_run(&eng.db, &run, "collected", &usage, cost, n, None).await?;
    Ok(out)
}

#[derive(Debug, Default, Clone)]
pub struct GateReport {
    pub ready: usize,
    pub held: usize,
    pub errors: usize,
    pub rules_compiled: usize,
    pub rules_skipped: Vec<(String, String)>,
}

enum Verdict {
    Ready,
    Held,
}

async fn finish(
    eng: &Engine,
    p: &Post,
    lint: &LintReport,
    j: &Judge,
    rounds: u32,
    ok: bool,
    env: &Env<'_>,
) -> Result<Verdict> {
    let gate = serde_json::json!({
        "lint": lint,
        "judge": j,
        "rounds": rounds,
        "voice_rules_compiled": env.voice.as_ref().map(|v| v.compiled),
        "voice_rules_skipped": env.voice.as_ref().map(|v| v.skipped.len()),
    })
    .to_string();
    if ok {
        store::set_status(&eng.db, &p.id, "ready", None, Some(&gate)).await?;
        Ok(Verdict::Ready)
    } else {
        store::set_status(
            &eng.db,
            &p.id,
            "held",
            Some(&hold_reason(lint, j)),
            Some(&gate),
        )
        .await?;
        Ok(Verdict::Held)
    }
}

async fn save(eng: &Engine, p: &Post) -> Result<()> {
    store::save_draft(
        &eng.db,
        &p.id,
        &Draft {
            title: &p.title,
            description: &p.description,
            body_md: &p.body_md,
            faq: &p.faq(),
            tags: &p.tags(),
            model: p.model.as_deref().unwrap_or(&eng.cfg.model),
        },
        "drafted",
    )
    .await
}

async fn gate_post(
    eng: &Engine,
    meter: &Meter,
    env: &Env<'_>,
    post: Post,
    first: Option<Judge>,
) -> Result<Verdict> {
    let mut p = post;
    let mut lint = env.lint(eng, &p);
    let mut judge = match first {
        Some(j) => j,
        None => judge_direct(eng, meter, env, &p).await?,
    };
    if passes(env.lang, &lint, &judge) {
        return finish(eng, &p, &lint, &judge, 0, true, env).await;
    }
    // 1. surgical fixes
    if surgical(&mut p, &judge) > 0 {
        save(eng, &p).await?;
        lint = env.lint(eng, &p);
        judge = judge_direct(eng, meter, env, &p).await?;
        if passes(env.lang, &lint, &judge) {
            return finish(eng, &p, &lint, &judge, 1, true, env).await;
        }
    }
    // 2. one regeneration with the notes
    let n = notes(&lint, &judge);
    let req = generate::article_request(eng, &env.gen_sys, &p, Some(&n));
    match eng.direct(meter, req).await? {
        Outcome::Ok { text, .. } => match parse_json::<generate::GenOut>(&text) {
            Ok(g) => {
                p.title = g.title.trim().to_string();
                p.description = g.meta_description.trim().to_string();
                p.body_md = g.body_md.trim().to_string();
                p.faq_json = store::js(&g.faq);
                p.tags_json = store::js(&g.tags);
                p.word_count = store::count_words(&p.body_md);
                save(eng, &p).await?;
            }
            Err(e) => {
                tracing::warn!("regen output unusable for {}: {e}", p.id);
                return finish(eng, &p, &lint, &judge, 2, false, env).await;
            }
        },
        other => {
            tracing::warn!(
                "regen for {} gave {:?}",
                p.id,
                std::mem::discriminant(&other)
            );
            return finish(eng, &p, &lint, &judge, 2, false, env).await;
        }
    }
    lint = env.lint(eng, &p);
    judge = judge_direct(eng, meter, env, &p).await?;
    let ok = passes(env.lang, &lint, &judge);
    finish(eng, &p, &lint, &judge, 2, ok, env).await
}

pub async fn run(
    eng: &Engine,
    lang: Option<&str>,
    limit: Option<usize>,
    batch: bool,
) -> Result<GateReport> {
    let prices = eng.prices()?;
    let langs: Vec<&str> = match lang {
        Some(l) => vec![super::check_lang(l)?],
        None => super::LANGS.to_vec(),
    };
    let mut rep = GateReport::default();
    let mut remaining = limit.unwrap_or(usize::MAX);
    for l in langs {
        let mut posts = store::with_status(&eng.db, Some(l), "drafted", None).await?;
        posts.truncate(remaining);
        if posts.is_empty() {
            continue;
        }
        remaining -= posts.len();
        // ~1.5 judge calls per post, plus a regeneration for roughly one post in four
        let est = (estimate::judge(&prices, batch) * 1.5
            + estimate::article(&prices, false) * 0.25)
            * posts.len() as f64;
        eng.ensure_budget(est, &format!("gating {} {l} posts", posts.len()))
            .await?;
        let voice = if l == "id" {
            let v = VoiceRules::load(
                eng.data.rules_json.as_deref(),
                eng.data.kalke_json.as_deref(),
            );
            if v.is_empty() {
                println!(
                    "gate: WARNING no Indonesian voice rules loaded (voice/rules.json missing); only the structural lint runs"
                );
            }
            rep.rules_compiled = v.compiled;
            rep.rules_skipped = v.skipped.clone();
            Some(v)
        } else {
            None
        };
        let others = generate::link_catalogue(eng, l).await?;
        let linkable: HashSet<String> = others.iter().map(|o| o.0.clone()).collect();
        let env = Env {
            lang: l,
            voice,
            linkable,
            allowed: super::allowed_urls(l),
            judge_sys: prompts::judge_system(&eng.data, l),
            gen_sys: prompts::gen_system(&eng.data, l, &others),
        };
        let meter = Meter::default();
        let mut firsts: HashMap<String, Judge> = HashMap::new();
        if batch {
            let items = posts
                .iter()
                .map(|p| (p.id.clone(), judge_request(eng, &env, p)))
                .collect();
            for (id, r) in run_batch(eng, "judge", l, items).await? {
                if let Ok(j) = r.map_err(anyhow::Error::msg).and_then(parse_judge) {
                    firsts.insert(id, j);
                }
            }
        }
        let results: Vec<(String, Result<Verdict>)> = stream::iter(posts)
            .map(|p| {
                let (env, meter) = (&env, &meter);
                let first = firsts.get(&p.id).cloned();
                async move {
                    let id = p.id.clone();
                    (id, gate_post(eng, meter, env, p, first).await)
                }
            })
            .buffer_unordered(generate::DIRECT_CONCURRENCY)
            .collect()
            .await;
        for (id, r) in results {
            match r {
                Ok(Verdict::Ready) => rep.ready += 1,
                Ok(Verdict::Held) => rep.held += 1,
                Err(e) => {
                    rep.errors += 1;
                    println!("gate: {id} left as drafted: {e:#}");
                }
            }
        }
        eng.record_direct("judge", Some(l), &meter, None).await?;
    }
    Ok(rep)
}
