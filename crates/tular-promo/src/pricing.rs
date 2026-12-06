#![allow(unused_variables)]
use crate::types::*;
use sqlx::SqliteConnection;
use tular_core::{Config, Db, Result, SiteCtx};

pub async fn quote(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    input: QuoteInput,
    mode: QuoteMode,
) -> Result<QuoteResult> {
    todo!("F2 promo")
}

/// Marks a held (or expired) quote committed and consumes its slots and code uses.
pub async fn commit_quote(
    conn: &mut SqliteConnection,
    site_id: &str,
    quote_id: &str,
    now: i64,
) -> Result<CommittedQuote> {
    todo!("F2 promo")
}

/// Manual/API conversions without a quote: validates and consumes slots/uses directly.
pub async fn evaluate_for_conversion(
    conn: &mut SqliteConnection,
    ctx: &SiteCtx,
    code: Option<&str>,
    r#ref: Option<&str>,
    customer: Option<&CustomerInput>,
    subtotal: i64,
    now: i64,
) -> Result<ConversionEval> {
    todo!("F2 promo")
}

/// Held quotes past `expires_at` become expired. Called by the worker every 60 s.
pub async fn release_expired(db: &Db, now: i64) -> Result<u64> {
    todo!("F2 promo")
}

/// On refund: `slots_used - 1` for each `conversion_promos` row and `codes.uses - 1`.
pub async fn refund_release(
    conn: &mut SqliteConnection,
    site_id: &str,
    conversion_id: &str,
) -> Result<()> {
    todo!("F2 promo")
}
