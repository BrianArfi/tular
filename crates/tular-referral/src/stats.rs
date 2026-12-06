#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Db, Result, SiteCtx};

/// `from`/`to` are unix seconds (UTC).
pub async fn overview(db: &Db, ctx: &SiteCtx, from: i64, to: i64) -> Result<Overview> {
    todo!("F2 referral")
}
