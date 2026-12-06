//! Database access for the blog. All writes go through `db.write`.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use tular_core::{Db, ids::new_id, time};

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct Post {
    pub id: String,
    pub lang: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub primary_keyword: String,
    pub keywords_json: String,
    pub pillar: String,
    pub kind: String,
    pub intent: String,
    pub angle: String,
    pub outline_json: String,
    pub link_slugs_json: String,
    pub body_md: String,
    pub faq_json: String,
    pub tags_json: String,
    pub word_count: i64,
    pub status: String,
    pub hold_reason: Option<String>,
    pub gate_json: Option<String>,
    pub publish_at: Option<i64>,
    pub model: Option<String>,
    pub run_id: Option<String>,
    pub gen_attempts: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Faq {
    pub q: String,
    pub a: String,
}

impl Post {
    pub fn faq(&self) -> Vec<Faq> {
        serde_json::from_str(&self.faq_json).unwrap_or_default()
    }
    pub fn tags(&self) -> Vec<String> {
        serde_json::from_str(&self.tags_json).unwrap_or_default()
    }
    pub fn keywords(&self) -> Vec<String> {
        serde_json::from_str(&self.keywords_json).unwrap_or_default()
    }
    pub fn outline(&self) -> Vec<String> {
        serde_json::from_str(&self.outline_json).unwrap_or_default()
    }
    pub fn link_slugs(&self) -> Vec<String> {
        serde_json::from_str(&self.link_slugs_json).unwrap_or_default()
    }
    pub fn is_public(&self, now: i64) -> bool {
        self.status == "ready" && self.publish_at.is_some_and(|t| t <= now)
    }
}

/// One planned article as produced by `blog plan`.
#[derive(Debug, Clone, Default)]
pub struct PlanItem {
    pub title: String,
    pub slug: String,
    pub primary_keyword: String,
    pub secondary_keywords: Vec<String>,
    pub pillar: String,
    pub kind: String,
    pub intent: String,
    pub angle: String,
    pub outline: Vec<String>,
    pub link_slugs: Vec<String>,
}

pub fn js<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

/// Insert a planned post. Returns the new id, or `None` when (lang, slug) already exists.
pub async fn insert_planned(db: &Db, lang: &str, it: &PlanItem) -> Result<Option<String>> {
    let id = new_id("blg");
    let now = time::now();
    let r = sqlx::query(
        "INSERT OR IGNORE INTO blog_posts
         (id, lang, slug, title, primary_keyword, keywords_json, pillar, kind, intent, angle,
          outline_json, link_slugs_json, status, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?, 'planned', ?, ?)",
    )
    .bind(&id)
    .bind(lang)
    .bind(&it.slug)
    .bind(&it.title)
    .bind(&it.primary_keyword)
    .bind(js(&it.secondary_keywords))
    .bind(&it.pillar)
    .bind(&it.kind)
    .bind(&it.intent)
    .bind(&it.angle)
    .bind(js(&it.outline))
    .bind(js(&it.link_slugs))
    .bind(now)
    .bind(now)
    .execute(&db.write)
    .await?;
    Ok((r.rows_affected() == 1).then_some(id))
}

pub async fn get(db: &Db, id: &str) -> Result<Option<Post>> {
    Ok(sqlx::query_as("SELECT * FROM blog_posts WHERE id = ?")
        .bind(id)
        .fetch_optional(&db.read)
        .await?)
}

pub async fn all_for_lang(db: &Db, lang: &str) -> Result<Vec<Post>> {
    Ok(
        sqlx::query_as("SELECT * FROM blog_posts WHERE lang = ? ORDER BY created_at, id")
            .bind(lang)
            .fetch_all(&db.read)
            .await?,
    )
}

pub async fn with_status(
    db: &Db,
    lang: Option<&str>,
    status: &str,
    limit: Option<i64>,
) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE status = ?1 AND (?2 IS NULL OR lang = ?2) ORDER BY created_at, id LIMIT ?3",
    )
    .bind(status)
    .bind(lang)
    .bind(limit.unwrap_or(1_000_000))
    .fetch_all(&db.read)
    .await?)
}

/// Planned posts nobody is generating right now.
pub async fn free_planned(db: &Db, lang: Option<&str>, limit: Option<i64>) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE status = 'planned' AND run_id IS NULL AND (?1 IS NULL OR lang = ?1)
         ORDER BY created_at, id LIMIT ?2",
    )
    .bind(lang)
    .bind(limit.unwrap_or(1_000_000))
    .fetch_all(&db.read)
    .await?)
}

pub async fn claim_for_run(db: &Db, ids: &[String], run_id: &str) -> Result<()> {
    let mut tx = db.write.begin().await?;
    for id in ids {
        sqlx::query("UPDATE blog_posts SET run_id = ?, updated_at = ? WHERE id = ?")
            .bind(run_id)
            .bind(time::now())
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Give a post back to the generator (batch item failed), counting the attempt.
pub async fn release(db: &Db, id: &str, hold_after: i64, reason: &str) -> Result<()> {
    sqlx::query(
        "UPDATE blog_posts SET run_id = NULL, gen_attempts = gen_attempts + 1,
           status = CASE WHEN gen_attempts + 1 >= ?2 THEN 'held' ELSE status END,
           hold_reason = CASE WHEN gen_attempts + 1 >= ?2 THEN ?3 ELSE hold_reason END,
           updated_at = ?4
         WHERE id = ?1",
    )
    .bind(id)
    .bind(hold_after)
    .bind(reason)
    .bind(time::now())
    .execute(&db.write)
    .await?;
    Ok(())
}

pub struct Draft<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub body_md: &'a str,
    pub faq: &'a [Faq],
    pub tags: &'a [String],
    pub model: &'a str,
}

pub fn count_words(md: &str) -> i64 {
    md.split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
        .count() as i64
}

pub async fn save_draft(db: &Db, id: &str, d: &Draft<'_>, status: &str) -> Result<()> {
    sqlx::query(
        "UPDATE blog_posts SET title=?, description=?, body_md=?, faq_json=?, tags_json=?, word_count=?,
           model=?, status=?, run_id=NULL, hold_reason=NULL, updated_at=? WHERE id=?",
    )
    .bind(d.title)
    .bind(d.description)
    .bind(d.body_md)
    .bind(js(&d.faq))
    .bind(js(&d.tags))
    .bind(count_words(d.body_md))
    .bind(d.model)
    .bind(status)
    .bind(time::now())
    .bind(id)
    .execute(&db.write)
    .await?;
    Ok(())
}

pub async fn set_status(
    db: &Db,
    id: &str,
    status: &str,
    reason: Option<&str>,
    gate: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE blog_posts SET status=?, hold_reason=?, gate_json=COALESCE(?, gate_json), run_id=NULL, updated_at=? WHERE id=?",
    )
    .bind(status)
    .bind(reason)
    .bind(gate)
    .bind(time::now())
    .bind(id)
    .execute(&db.write)
    .await?;
    Ok(())
}

pub async fn set_publish_at(db: &Db, id: &str, at: Option<i64>) -> Result<()> {
    sqlx::query("UPDATE blog_posts SET publish_at=?, updated_at=? WHERE id=?")
        .bind(at)
        .bind(time::now())
        .bind(id)
        .execute(&db.write)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------- runs

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Run {
    pub id: String,
    pub kind: String,
    pub lang: Option<String>,
    pub batch_id: Option<String>,
    pub status: String,
    pub request_count: i64,
}

pub async fn new_run(
    db: &Db,
    kind: &str,
    lang: Option<&str>,
    batch_id: Option<&str>,
    status: &str,
    requests: i64,
) -> Result<String> {
    let id = new_id("run");
    sqlx::query(
        "INSERT INTO blog_runs (id, kind, lang, batch_id, status, request_count, created_at) VALUES (?,?,?,?,?,?,?)",
    )
    .bind(&id)
    .bind(kind)
    .bind(lang)
    .bind(batch_id)
    .bind(status)
    .bind(requests)
    .bind(time::now())
    .execute(&db.write)
    .await?;
    Ok(id)
}

/// Add usage and cost to a run and close it.
pub async fn finish_run(
    db: &Db,
    id: &str,
    status: &str,
    u: &super::claude::Usage,
    cost: f64,
    requests: i64,
    error: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE blog_runs SET status=?, request_count=?, input_tokens=input_tokens+?, output_tokens=output_tokens+?,
           cache_read_tokens=cache_read_tokens+?, cache_write_tokens=cache_write_tokens+?, cost_usd=cost_usd+?,
           ended_at=?, error=? WHERE id=?",
    )
    .bind(status)
    .bind(requests)
    .bind(u.input)
    .bind(u.output)
    .bind(u.cache_read)
    .bind(u.cache_write)
    .bind(cost)
    .bind(time::now())
    .bind(error)
    .bind(id)
    .execute(&db.write)
    .await?;
    Ok(())
}

pub async fn open_batch_runs(db: &Db) -> Result<Vec<Run>> {
    Ok(sqlx::query_as(
        "SELECT id, kind, lang, batch_id, status, request_count FROM blog_runs
         WHERE status = 'submitted' AND batch_id IS NOT NULL ORDER BY created_at",
    )
    .fetch_all(&db.read)
    .await?)
}

pub async fn spent_total(db: &Db) -> Result<f64> {
    let (s,): (f64,) = sqlx::query_as("SELECT COALESCE(SUM(cost_usd), 0.0) FROM blog_runs")
        .fetch_one(&db.read)
        .await?;
    Ok(s)
}

// ---------------------------------------------------------------- public reads

pub async fn public_page(
    db: &Db,
    lang: &str,
    now: i64,
    limit: i64,
    offset: i64,
) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE lang=? AND status='ready' AND publish_at IS NOT NULL AND publish_at<=?
         ORDER BY publish_at DESC, id DESC LIMIT ? OFFSET ?",
    )
    .bind(lang)
    .bind(now)
    .bind(limit)
    .bind(offset)
    .fetch_all(&db.read)
    .await?)
}

pub async fn public_count(db: &Db, lang: &str, now: i64) -> Result<i64> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM blog_posts WHERE lang=? AND status='ready' AND publish_at IS NOT NULL AND publish_at<=?",
    )
    .bind(lang)
    .bind(now)
    .fetch_one(&db.read)
    .await?;
    Ok(n)
}

pub async fn public_by_slug(db: &Db, lang: &str, slug: &str, now: i64) -> Result<Option<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE lang=? AND slug=? AND status='ready' AND publish_at IS NOT NULL AND publish_at<=?",
    )
    .bind(lang)
    .bind(slug)
    .bind(now)
    .fetch_optional(&db.read)
    .await?)
}

pub async fn related(db: &Db, post: &Post, now: i64, n: i64) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE lang=? AND pillar=? AND id<>? AND status='ready' AND publish_at IS NOT NULL AND publish_at<=?
         ORDER BY publish_at DESC LIMIT ?",
    )
    .bind(&post.lang)
    .bind(&post.pillar)
    .bind(&post.id)
    .bind(now)
    .bind(n)
    .fetch_all(&db.read)
    .await?)
}

/// (older, newer) neighbours of a public post.
pub async fn neighbours(db: &Db, post: &Post, now: i64) -> Result<(Option<Post>, Option<Post>)> {
    let at = post.publish_at.unwrap_or(0);
    let older = sqlx::query_as(
        "SELECT * FROM blog_posts WHERE lang=? AND status='ready' AND publish_at IS NOT NULL AND publish_at<? ORDER BY publish_at DESC LIMIT 1",
    )
    .bind(&post.lang)
    .bind(at)
    .fetch_optional(&db.read)
    .await?;
    let newer = sqlx::query_as(
        "SELECT * FROM blog_posts WHERE lang=? AND status='ready' AND publish_at>? AND publish_at<=? ORDER BY publish_at ASC LIMIT 1",
    )
    .bind(&post.lang)
    .bind(at)
    .bind(now)
    .fetch_optional(&db.read)
    .await?;
    Ok((older, newer))
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StockRow {
    pub lang: String,
    pub status: String,
    pub n: i64,
}

pub async fn counts(db: &Db) -> Result<Vec<StockRow>> {
    Ok(sqlx::query_as(
        "SELECT lang, status, COUNT(*) AS n FROM blog_posts GROUP BY lang, status ORDER BY lang, status",
    )
    .fetch_all(&db.read)
    .await?)
}

/// Ready posts with a publish time after `now`, earliest first.
pub async fn upcoming(db: &Db, lang: Option<&str>, now: i64, limit: i64) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE status='ready' AND publish_at>? AND (?2 IS NULL OR lang=?2)
         ORDER BY publish_at, id LIMIT ?3",
    )
    .bind(now)
    .bind(lang)
    .bind(limit)
    .fetch_all(&db.read)
    .await?)
}

pub async fn last_publish_at(db: &Db, lang: &str) -> Result<Option<i64>> {
    let (t,): (Option<i64>,) =
        sqlx::query_as("SELECT MAX(publish_at) FROM blog_posts WHERE lang=? AND status='ready'")
            .bind(lang)
            .fetch_one(&db.read)
            .await?;
    Ok(t)
}

pub async fn held(db: &Db) -> Result<Vec<Post>> {
    Ok(
        sqlx::query_as("SELECT * FROM blog_posts WHERE status='held' ORDER BY updated_at DESC")
            .fetch_all(&db.read)
            .await?,
    )
}

/// Public posts for sitemap/feed/llms: newest first.
pub async fn public_recent(db: &Db, lang: &str, now: i64, limit: i64) -> Result<Vec<Post>> {
    public_page(db, lang, now, limit, 0).await
}

pub async fn public_since(db: &Db, now: i64, since: i64) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE status='ready' AND publish_at IS NOT NULL AND publish_at>? AND publish_at<=? ORDER BY publish_at",
    )
    .bind(since)
    .bind(now)
    .fetch_all(&db.read)
    .await?)
}

pub async fn public_all(db: &Db, now: i64) -> Result<Vec<Post>> {
    Ok(sqlx::query_as(
        "SELECT * FROM blog_posts WHERE status='ready' AND publish_at IS NOT NULL AND publish_at<=? ORDER BY lang, publish_at DESC",
    )
    .bind(now)
    .fetch_all(&db.read)
    .await?)
}
