#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Config, Db, Page, Result, Secrets, SiteCtx};

/// Normative algorithm: contract section 6 "Conversion recording algorithm". One `db.write` transaction.
pub async fn record(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    input: ConversionInput,
    source: ConversionSource,
) -> Result<ConversionResult> {
    todo!("F2 referral")
}

pub async fn refund(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Conversion> {
    todo!("F2 referral")
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<ConversionStatus>,
    affiliate_id: Option<&str>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Conversion>> {
    todo!("F2 referral")
}

pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Conversion> {
    todo!("F2 referral")
}
