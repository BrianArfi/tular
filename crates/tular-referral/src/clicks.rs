#![allow(unused_variables)]
use crate::types::*;
use tular_core::{Db, Result, Secrets, Site};

/// Unique per `visitor_hash + affiliate` per UTC day. Returns the affiliate id,
/// or `None` for an unknown or blocked code.
#[allow(clippy::too_many_arguments)]
pub async fn track(
    db: &Db,
    secrets: &Secrets,
    site: &Site,
    code: &str,
    ip: &str,
    ua: &str,
    source: ClickSource,
    referer: Option<&str>,
) -> Result<Option<String>> {
    todo!("F2 referral")
}
