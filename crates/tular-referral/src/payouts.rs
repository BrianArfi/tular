#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Config, Db, Page, Result, Secrets, SiteCtx};

/// Requires payout details; amount = available; available >= `program.min_payout` else Validation.
pub async fn request(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    site_id: &str,
    affiliate_id: &str,
) -> Result<Payout> {
    todo!("F2 referral")
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<PayoutStatus>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Payout>> {
    todo!("F2 referral")
}

/// Commissions in the payout become `paid`; enqueues `payout_paid_email` + webhook `payout.paid`.
pub async fn mark_paid(db: &Db, ctx: &SiteCtx, id: &str, note: &str) -> Result<Payout> {
    todo!("F2 referral")
}

/// Commissions go back to `approved` with `payout_id` NULL.
pub async fn reject(db: &Db, ctx: &SiteCtx, id: &str, note: &str) -> Result<Payout> {
    todo!("F2 referral")
}

pub async fn list_for_affiliate(db: &Db, site_id: &str, affiliate_id: &str) -> Result<Vec<Payout>> {
    todo!("F2 referral")
}
