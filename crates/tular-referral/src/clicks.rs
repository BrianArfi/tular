use crate::types::*;
use tular_core::{Db, Result, Secrets, Site, time};

/// Unique per `visitor_hash + affiliate` per UTC day. Returns the affiliate id,
/// or `None` for an unknown, disabled or blocked code.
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
    let Some(resolved) = tular_promo::codes::resolve(&db.read, &site.id, code).await? else {
        return Ok(None);
    };
    if resolved.code.status != tular_promo::CodeStatus::Active {
        return Ok(None);
    }
    let Some(aff_id) = resolved.affiliate_id else {
        return Ok(None);
    };
    let status: Option<AffiliateStatus> =
        sqlx::query_scalar("SELECT status FROM affiliates WHERE id = ? AND site_id = ?")
            .bind(&aff_id)
            .bind(&site.id)
            .fetch_optional(&db.read)
            .await?;
    if status.is_none_or(|s| s == AffiliateStatus::Blocked) {
        return Ok(None);
    }
    let now = time::now();
    let day_start = now - now.rem_euclid(86_400);
    let hash = secrets.visitor_hash(&time::day_key(now), ip, ua);
    let referer: Option<String> = referer
        .map(|r| r.chars().take(500).collect::<String>())
        .filter(|r| !r.is_empty());
    sqlx::query(
        "INSERT INTO clicks (site_id, affiliate_id, ts, visitor_hash, source, referer)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6
         WHERE NOT EXISTS (
           SELECT 1 FROM clicks WHERE affiliate_id = ?2 AND visitor_hash = ?4 AND ts >= ?7
         )",
    )
    .bind(&site.id)
    .bind(&aff_id)
    .bind(now)
    .bind(&hash)
    .bind(source)
    .bind(referer)
    .bind(day_start)
    .execute(&db.write)
    .await?;
    Ok(Some(aff_id))
}
