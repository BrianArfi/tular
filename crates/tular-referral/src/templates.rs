#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Account, Config, Db, Result, Site, SiteCtx};

/// All five kinds (stored override or default).
pub async fn list(db: &Db, ctx: &SiteCtx) -> Result<Vec<Template>> {
    todo!("F2 referral")
}

pub async fn upsert(
    db: &Db,
    ctx: &SiteCtx,
    kind: TemplateKind,
    input: TemplateInput,
) -> Result<Template> {
    todo!("F2 referral")
}

/// Delete the override: back to the default.
pub async fn reset(db: &Db, ctx: &SiteCtx, kind: TemplateKind) -> Result<()> {
    todo!("F2 referral")
}

/// Plain `{var}` replacement; unknown vars are left as-is. Appends the branding line to
/// `share` (and the footer logic for emails lives in the worker) when `limits::branding_on`.
pub async fn render(
    db: &Db,
    cfg: &Config,
    site: &Site,
    account: &Account,
    kind: TemplateKind,
    vars: &Vars,
) -> Result<Rendered> {
    todo!("F2 referral")
}

pub async fn preview(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    kind: TemplateKind,
    input: Option<TemplateInput>,
) -> Result<Rendered> {
    todo!("F2 referral")
}

pub fn defaults(kind: TemplateKind) -> Template {
    todo!("F2 referral")
}
