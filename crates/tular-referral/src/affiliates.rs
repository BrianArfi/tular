#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Account, Config, Db, Page, Result, Secrets, Site, SiteCtx, mail::Mailer};

// portal_url = {base_url}/a/{raw_portal_token}; link = {base_url}/r/{site_slug}/{code}

/// Unique email/phone per site (else Conflict); parent via `parent_code` (affiliate code of the same site).
pub async fn create(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    input: NewAffiliate,
    source: AffiliateSource,
) -> Result<CreatedAffiliate> {
    todo!("F2 referral")
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<AffiliateStatus>,
    q: Option<&str>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Affiliate>> {
    todo!("F2 referral")
}

/// With stats.
pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Affiliate> {
    todo!("F2 referral")
}

pub async fn update(db: &Db, ctx: &SiteCtx, id: &str, patch: AffiliatePatch) -> Result<Affiliate> {
    todo!("F2 referral")
}

/// Returns the new `portal_url`.
pub async fn rotate_portal(db: &Db, cfg: &Config, ctx: &SiteCtx, id: &str) -> Result<String> {
    todo!("F2 referral")
}

pub async fn stats(db: &Db, site_id: &str, affiliate_id: &str) -> Result<AffiliateStats> {
    todo!("F2 referral")
}

pub async fn referrals(
    db: &Db,
    site_id: &str,
    affiliate_id: &str,
    limit: i64,
) -> Result<Vec<Referral>> {
    todo!("F2 referral")
}

/// Public portal lookup by raw token.
pub async fn by_portal_token(db: &Db, raw: &str) -> Result<(Site, Affiliate)> {
    todo!("F2 referral")
}

pub async fn share_kit(
    db: &Db,
    cfg: &Config,
    site: &Site,
    account: &Account,
    affiliate_id: &str,
) -> Result<ShareKit> {
    todo!("F2 referral")
}

pub async fn by_share_token(db: &Db, cfg: &Config, site_id: &str, token: &str) -> Result<ShareKit> {
    todo!("F2 referral")
}

/// Public `/j/{slug}` signup. Requires `program.open_signup`; status `pending` when
/// `signup_requires_approval`.
#[allow(clippy::too_many_arguments)]
pub async fn signup(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    site_slug: &str,
    name: &str,
    email: Option<&str>,
    phone: Option<&str>,
    parent_code: Option<&str>,
) -> Result<CreatedAffiliate> {
    todo!("F2 referral")
}

/// Rotates the token and emails `portal_link_email`. Always `Ok` (no account enumeration).
pub async fn request_portal_link(
    db: &Db,
    cfg: &Config,
    mailer: &dyn Mailer,
    site_slug: &str,
    email: &str,
) -> Result<()> {
    todo!("F2 referral")
}

pub async fn set_payout_details(
    db: &Db,
    secrets: &Secrets,
    site_id: &str,
    affiliate_id: &str,
    details: PayoutDetails,
) -> Result<()> {
    todo!("F2 referral")
}
