#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Db, Result, SiteCtx};

pub async fn get(db: &Db, ctx: &SiteCtx) -> Result<Option<Program>> {
    todo!("F2 referral")
}

pub async fn upsert(db: &Db, ctx: &SiteCtx, input: ProgramInput) -> Result<Program> {
    todo!("F2 referral")
}
