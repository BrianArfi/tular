use crate::{Db, error::Result, time};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection};
use utoipa::ToSchema;

const LOCK_SECONDS: i64 = 300;
const BACKOFF_BASE_SECONDS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub site_id: Option<String>,
    #[sqlx(json)]
    pub payload: serde_json::Value,
    pub run_at: i64,
    pub attempts: i64,
    pub max_attempts: i64,
    pub status: String,
    pub last_error: Option<String>,
    pub locked_until: Option<i64>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

/// Queue a job inside the caller's transaction (so it commits or rolls back with the business write).
pub async fn enqueue(
    conn: &mut SqliteConnection,
    kind: &str,
    site_id: Option<&str>,
    payload: serde_json::Value,
    run_at: i64,
) -> Result<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO jobs (kind, site_id, payload, run_at, created_at) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(kind)
    .bind(site_id)
    .bind(payload.to_string())
    .bind(run_at)
    .bind(time::now())
    .fetch_one(conn)
    .await?;
    Ok(id)
}

/// Move up to `limit` due queued jobs to `running` (locked for 5 minutes) and return them.
pub async fn claim_due(db: &Db, now: i64, limit: i64) -> Result<Vec<Job>> {
    Ok(sqlx::query_as::<_, Job>(
        "UPDATE jobs SET status = 'running', locked_until = ?
         WHERE id IN (
           SELECT id FROM jobs WHERE status = 'queued' AND run_at <= ?
           ORDER BY run_at, id LIMIT ?
         ) RETURNING *",
    )
    .bind(now + LOCK_SECONDS)
    .bind(now)
    .bind(limit.max(0))
    .fetch_all(&db.write)
    .await?)
}

pub async fn complete(db: &Db, id: i64) -> Result<()> {
    complete_via(db, id, false).await
}

/// Like [`complete`]; `own_smtp` marks an email sent through the site's own SMTP, which the
/// monthly quota and the daily cap do not count.
pub async fn complete_via(db: &Db, id: i64, own_smtp: bool) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET status = 'done', locked_until = NULL, finished_at = ?, via_own_smtp = ? WHERE id = ?",
    )
    .bind(time::now())
    .bind(own_smtp)
    .bind(id)
    .execute(&db.write)
    .await?;
    Ok(())
}

pub async fn skip(db: &Db, id: i64, reason: &str) -> Result<()> {
    sqlx::query(
        "UPDATE jobs SET status = 'skipped', last_error = ?, locked_until = NULL, finished_at = ? WHERE id = ?",
    )
    .bind(reason)
    .bind(time::now())
    .bind(id)
    .execute(&db.write)
    .await?;
    Ok(())
}

/// Record a failure. `attempts` goes up by one; the job is retried after
/// `30s * 2^attempts_before_this_failure` (30s, 60s, 120s, ...) until `max_attempts`, then it is `failed`.
pub async fn fail(db: &Db, id: i64, err: &str, now: i64) -> Result<()> {
    let mut tx = db.write.begin().await?;
    let row: Option<(i64, i64)> =
        sqlx::query_as("SELECT attempts, max_attempts FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((attempts, max_attempts)) = row else {
        return Err(crate::Error::NotFound);
    };
    let next = attempts + 1;
    if next >= max_attempts {
        sqlx::query(
            "UPDATE jobs SET status = 'failed', attempts = ?, last_error = ?, locked_until = NULL, finished_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(err)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    } else {
        let delay = BACKOFF_BASE_SECONDS.saturating_mul(1i64 << attempts.clamp(0, 30));
        sqlx::query(
            "UPDATE jobs SET status = 'queued', attempts = ?, last_error = ?, locked_until = NULL, run_at = ? WHERE id = ?",
        )
        .bind(next)
        .bind(err)
        .bind(now + delay)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Jobs stuck in `running` past their lock go back to `queued` (worker crashed).
pub async fn requeue_stale(db: &Db, now: i64) -> Result<u64> {
    let r = sqlx::query(
        "UPDATE jobs SET status = 'queued', locked_until = NULL
         WHERE status = 'running' AND locked_until < ?",
    )
    .bind(now)
    .execute(&db.write)
    .await?;
    Ok(r.rows_affected())
}
