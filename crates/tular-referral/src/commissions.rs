#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Db, Page, Result, SiteCtx};

/// `pending` commissions whose `approve_at <= now` become `approved`. Returns how many.
pub async fn approve_due(db: &Db, now: i64) -> Result<u64> {
    todo!("F2 referral")
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    filter: CommissionFilter,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Commission>> {
    todo!("F2 referral")
}
