#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Config, Db, Result, SiteCtx};

pub async fn create(db: &Db, cfg: &Config, ctx: &SiteCtx, input: NewPromo) -> Result<Promo> {
    todo!("F2 promo")
}

pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Promo> {
    todo!("F2 promo")
}

pub async fn list(db: &Db, ctx: &SiteCtx, status: Option<PromoStatus>) -> Result<Vec<Promo>> {
    todo!("F2 promo")
}

pub async fn update(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    id: &str,
    patch: PromoPatch,
) -> Result<Promo> {
    todo!("F2 promo")
}

pub async fn slots(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Slots> {
    todo!("F2 promo")
}

pub async fn stats(db: &Db, ctx: &SiteCtx, id: &str) -> Result<PromoStats> {
    todo!("F2 promo")
}
