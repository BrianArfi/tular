//! Server-side blog: Claude-generated articles, a daily release clock, SEO plumbing.
//!
//! Off unless `TULAR_BLOG_DIR` is set (see `docs/BLOG.md`). The engine (plan, generate, gate,
//! schedule) runs from the `tular blog ...` CLI; the public pages only read the database.
pub mod claude;
pub mod cli;
pub mod export;
pub mod gate;
pub mod generate;
pub mod lint;
pub mod md;
pub mod plan;
pub mod prompts;
pub mod schedule;
pub mod store;
pub mod web;

use anyhow::{Context, bail};
use std::path::{Path, PathBuf};

pub const LANGS: [&str; 2] = ["id", "en"];

/// Offset of Indonesian western time, the clock the release schedule runs on.
pub const WIB_OFFSET_HOURS: i8 = 7;

/// Blog settings read from the environment. `None` from [`BlogCfg::from_lookup`] = blog off.
#[derive(Clone)]
pub struct BlogCfg {
    pub dir: PathBuf,
    pub api_key: Option<String>,
    pub api_base: String,
    pub model: String,
    pub budget_usd: f64,
    pub indexnow_key: Option<String>,
    pub indexnow_url: String,
    pub price_in: Option<f64>,
    pub price_out: Option<f64>,
}

impl std::fmt::Debug for BlogCfg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlogCfg")
            .field("dir", &self.dir)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("api_base", &self.api_base)
            .field("model", &self.model)
            .field("budget_usd", &self.budget_usd)
            .finish()
    }
}

impl BlogCfg {
    pub fn from_env() -> anyhow::Result<Option<BlogCfg>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<BlogCfg>> {
        let non_empty = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(dir) = non_empty("TULAR_BLOG_DIR") else {
            return Ok(None);
        };
        let num = |k: &str| -> anyhow::Result<Option<f64>> {
            match non_empty(k) {
                Some(v) => {
                    let n: f64 = v.parse().with_context(|| format!("{k} must be a number"))?;
                    if !(n.is_finite() && n >= 0.0) {
                        bail!("{k} must be 0 or more");
                    }
                    Ok(Some(n))
                }
                None => Ok(None),
            }
        };
        Ok(Some(BlogCfg {
            dir: PathBuf::from(dir),
            api_key: non_empty("ANTHROPIC_API_KEY"),
            api_base: non_empty("TULAR_ANTHROPIC_BASE_URL")
                .unwrap_or_else(|| "https://api.anthropic.com".into())
                .trim_end_matches('/')
                .to_string(),
            model: non_empty("TULAR_BLOG_MODEL").unwrap_or_else(|| "claude-opus-5-5".into()),
            budget_usd: num("TULAR_BLOG_BUDGET_USD")?.unwrap_or(75.0),
            indexnow_key: non_empty("TULAR_INDEXNOW_KEY")
                .filter(|k| k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')),
            indexnow_url: non_empty("TULAR_INDEXNOW_URL")
                .unwrap_or_else(|| "https://api.indexnow.org/indexnow".into()),
            price_in: num("TULAR_BLOG_PRICE_IN")?,
            price_out: num("TULAR_BLOG_PRICE_OUT")?,
        }))
    }
}

/// Editorial inputs from the data dir.
#[derive(Debug, Clone, Default)]
pub struct BlogData {
    pub strategy_id: String,
    pub strategy_en: String,
    pub facts: String,
    pub competitors: Vec<String>,
    pub voice_guide: Option<String>,
    pub rules_json: Option<String>,
    pub kalke_json: Option<String>,
}

fn read_opt(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .filter(|s| !s.trim().is_empty())
}

impl BlogData {
    pub fn load(dir: &Path) -> anyhow::Result<BlogData> {
        let need = |name: &str| -> anyhow::Result<String> {
            read_opt(&dir.join(name)).with_context(|| {
                format!(
                    "{} is missing or empty in the blog data dir",
                    dir.join(name).display()
                )
            })
        };
        Ok(BlogData {
            strategy_id: need("strategy.id.md")?,
            strategy_en: need("strategy.en.md")?,
            facts: need("facts.md")?,
            competitors: read_opt(&dir.join("competitors.txt"))
                .map(|s| {
                    s.lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .collect()
                })
                .unwrap_or_default(),
            voice_guide: read_opt(&dir.join("voice/panduan_bahasa_id.md")),
            rules_json: read_opt(&dir.join("voice/rules.json")),
            kalke_json: read_opt(&dir.join("voice/kalke_idiom.json")),
        })
    }

    pub fn strategy(&self, lang: &str) -> &str {
        if lang == "en" {
            &self.strategy_en
        } else {
            &self.strategy_id
        }
    }
}

pub fn check_lang(lang: &str) -> anyhow::Result<&'static str> {
    LANGS
        .iter()
        .copied()
        .find(|l| *l == lang)
        .ok_or_else(|| anyhow::anyhow!("lang must be id or en, got {lang}"))
}

/// URL prefix of a language's blog: `/blog` or `/en/blog`.
pub fn blog_prefix(lang: &str) -> &'static str {
    if lang == "en" { "/en/blog" } else { "/blog" }
}

/// Site pages a post may link to, per language. Every entry is checked against the real router
/// in the tests (`allowed_urls_are_routable`).
pub fn allowed_urls(lang: &str) -> Vec<&'static str> {
    if lang == "en" {
        vec![
            "/en",
            "/en/demo",
            "/en/docs",
            "/en/docs/mcp",
            "/docs/api",
            "/en/privacy",
            "/en/terms",
            "/en/blog",
        ]
    } else {
        vec![
            "/",
            "/demo",
            "/docs",
            "/docs/mcp",
            "/docs/api",
            "/privacy",
            "/terms",
            "/blog",
        ]
    }
}

// ------------------------------------------------------------------ engine context

use claude::{Claude, Outcome, Prices, Usage};
use std::sync::Mutex;
use tular_core::Db;

/// Everything the CLI stages need: database, settings, editorial inputs, API client.
pub struct Engine {
    pub db: Db,
    pub cfg: BlogCfg,
    pub data: BlogData,
    pub base_url: String,
    claude: Option<Claude>,
    /// How often batch jobs are polled (60 s; `TULAR_BLOG_POLL_MS` overrides, tests use a few ms).
    pub poll: std::time::Duration,
}

/// Token and request totals of one stage; turned into a `blog_runs` row when the stage ends.
#[derive(Default)]
pub struct Meter {
    inner: Mutex<(Usage, i64)>,
}

impl Meter {
    pub fn add(&self, u: &Usage) {
        if let Ok(mut g) = self.inner.lock() {
            g.0.add(u);
            g.1 += 1;
        }
    }
    pub fn totals(&self) -> (Usage, i64) {
        self.inner.lock().map(|g| *g).unwrap_or_default()
    }
}

impl Engine {
    pub fn new(db: Db, cfg: BlogCfg, base_url: &str) -> anyhow::Result<Engine> {
        let data = BlogData::load(&cfg.dir)?;
        Self::with_data(db, cfg, data, base_url)
    }

    pub fn with_data(
        db: Db,
        cfg: BlogCfg,
        data: BlogData,
        base_url: &str,
    ) -> anyhow::Result<Engine> {
        let claude = match &cfg.api_key {
            Some(k) => {
                let mut c = Claude::new(&cfg.api_base, k)?;
                if let Some(ms) = std::env::var("TULAR_BLOG_BACKOFF_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                {
                    c.backoff_ms = ms;
                }
                Some(c)
            }
            None => None,
        };
        Ok(Engine {
            db,
            cfg,
            data,
            base_url: base_url.trim_end_matches('/').to_string(),
            claude,
            poll: std::time::Duration::from_millis(
                std::env::var("TULAR_BLOG_POLL_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(60_000),
            ),
        })
    }

    /// Backoff base for API retries (tests use 1 ms).
    pub fn set_backoff_ms(&mut self, ms: u64) {
        if let Some(c) = self.claude.as_mut() {
            c.backoff_ms = ms;
        }
    }

    pub fn claude(&self) -> anyhow::Result<&Claude> {
        self.claude.as_ref().context(
            "ANTHROPIC_API_KEY is not set (it is read from the environment, never from a file)",
        )
    }

    pub fn prices(&self) -> anyhow::Result<Prices> {
        claude::prices(&self.cfg.model, self.cfg.price_in, self.cfg.price_out).with_context(|| {
            format!(
                "no price known for model {}; set TULAR_BLOG_PRICE_IN and TULAR_BLOG_PRICE_OUT (USD per million tokens)",
                self.cfg.model
            )
        })
    }

    /// Refuse work that would push total spend over the budget. Prints the numbers.
    pub async fn ensure_budget(&self, estimate: f64, what: &str) -> anyhow::Result<()> {
        let spent = store::spent_total(&self.db).await?;
        let budget = self.cfg.budget_usd;
        println!(
            "budget: spent ${spent:.2} + estimate ${estimate:.2} for {what} vs limit ${budget:.2}"
        );
        if spent + estimate > budget {
            bail!(
                "refusing {what}: spent ${spent:.2} + estimate ${estimate:.2} would exceed TULAR_BLOG_BUDGET_USD ${budget:.2}"
            );
        }
        Ok(())
    }

    /// One direct call, counted in `meter`.
    pub async fn direct(&self, meter: &Meter, body: serde_json::Value) -> anyhow::Result<Outcome> {
        let o = self.claude()?.message(body).await?;
        meter.add(&o.usage());
        Ok(o)
    }

    /// Close a direct-call stage: one `blog_runs` row with the usage and cost.
    pub async fn record_direct(
        &self,
        kind: &str,
        lang: Option<&str>,
        meter: &Meter,
        error: Option<&str>,
    ) -> anyhow::Result<f64> {
        let (u, n) = meter.totals();
        let cost = claude::cost_usd(&self.prices()?, &u, false);
        let id = store::new_run(&self.db, kind, lang, None, "ok", n).await?;
        store::finish_run(
            &self.db,
            &id,
            if error.is_some() { "failed" } else { "ok" },
            &u,
            cost,
            n,
            error,
        )
        .await?;
        Ok(cost)
    }
}

/// Per-item cost estimates (USD) for the budget guard. Deliberately on the high side.
pub mod estimate {
    use super::claude::{Prices, Usage, cost_usd};

    pub fn plan_chunk(p: &Prices) -> f64 {
        cost_usd(
            p,
            &Usage {
                input: 3_000,
                output: 14_000,
                cache_read: 6_000,
                cache_write: 0,
            },
            false,
        )
    }
    pub fn article(p: &Prices, batch: bool) -> f64 {
        cost_usd(
            p,
            &Usage {
                input: 3_000,
                output: 9_000,
                cache_read: 12_000,
                cache_write: 0,
            },
            batch,
        )
    }
    pub fn judge(p: &Prices, batch: bool) -> f64 {
        cost_usd(
            p,
            &Usage {
                input: 3_000,
                output: 3_000,
                cache_read: 12_000,
                cache_write: 0,
            },
            batch,
        )
    }
}
