#![allow(unused_variables)]
use crate::types::*;
use sqlx::SqliteConnection;
use tular_core::{Config, Db, Result, Secrets, SiteCtx};

pub async fn list(db: &Db, ctx: &SiteCtx) -> Result<Vec<Webhook>> {
    todo!("F2 referral")
}

/// SSRF guard (hosted mode): https only, every resolved IP must be public.
/// `cfg` is needed to know the mode (see Deviations).
pub async fn create(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    url: &str,
    events: Vec<String>,
) -> Result<CreatedWebhook> {
    todo!("F2 referral")
}

pub async fn delete(db: &Db, ctx: &SiteCtx, id: &str) -> Result<()> {
    todo!("F2 referral")
}

pub async fn secret(db: &Db, secrets: &Secrets, ctx: &SiteCtx, id: &str) -> Result<String> {
    todo!("F2 referral")
}

/// Enqueue one `deliver_webhook` job per matching active webhook (inside the caller's transaction).
pub async fn emit(
    conn: &mut SqliteConnection,
    site_id: &str,
    event: &str,
    payload: serde_json::Value,
) -> Result<()> {
    todo!("F2 referral")
}
