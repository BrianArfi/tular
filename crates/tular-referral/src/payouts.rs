use crate::{
    affiliates, program,
    types::*,
    util::{audit_tx, decode_cursor, encode_cursor},
    webhooks,
};
use sqlx::SqliteExecutor;
use tular_core::{
    Config, Db, Error, Page, Result, Secrets, SiteCtx, ids::new_id, invalid, jobs, time,
};

const DEFAULT_MIN_PAYOUT: i64 = 50_000;

#[derive(Debug, sqlx::FromRow)]
struct PayoutRow {
    id: String,
    affiliate_id: String,
    affiliate_name: String,
    amount: i64,
    destination_enc: String,
    status: PayoutStatus,
    note: String,
    requested_at: i64,
    decided_at: Option<i64>,
}

const PAYOUT_SELECT: &str =
    "SELECT p.id, p.affiliate_id, a.name AS affiliate_name, p.amount, p.destination_enc,
    p.status, p.note, p.requested_at, p.decided_at
    FROM payouts p JOIN affiliates a ON a.id = p.affiliate_id";

fn dto(r: PayoutRow, secrets: Option<&Secrets>) -> Payout {
    let destination = secrets
        .and_then(|s| s.decrypt(&r.destination_enc).ok())
        .and_then(|j| serde_json::from_str::<PayoutDetails>(&j).ok());
    Payout {
        id: r.id,
        affiliate_id: r.affiliate_id,
        affiliate_name: r.affiliate_name,
        amount: r.amount,
        destination,
        status: r.status,
        note: r.note,
        requested_at: time::to_rfc3339(r.requested_at),
        decided_at: r.decided_at.map(time::to_rfc3339),
    }
}

async fn load<'e, E: SqliteExecutor<'e>>(ex: E, site_id: &str, id: &str) -> Result<PayoutRow> {
    Ok(sqlx::query_as::<_, PayoutRow>(sqlx::AssertSqlSafe(format!(
        "{PAYOUT_SELECT} WHERE p.id = ? AND p.site_id = ?"
    )))
    .bind(id)
    .bind(site_id)
    .fetch_one(ex)
    .await?)
}

/// Requires payout details; amount = available; available >= `program.min_payout` else Validation.
/// The returned payout carries the decrypted destination (the affiliate's own data).
pub async fn request(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    site_id: &str,
    affiliate_id: &str,
) -> Result<Payout> {
    let _ = cfg;
    let now = time::now();
    let mut tx = db.write.begin().await?;
    let aff = affiliates::load_row(&mut *tx, site_id, affiliate_id).await?;
    if aff.status != AffiliateStatus::Active {
        return Err(invalid(
            "affiliate",
            "affiliate_not_active",
            "affiliate is not active",
        ));
    }
    let enc = aff.payout_details_enc.clone().ok_or_else(|| {
        invalid(
            "payout_details",
            "payout_details_required",
            "set payout details before requesting a payout",
        )
    })?;
    let min = program::load(&mut *tx, site_id)
        .await?
        .map(|p| p.min_payout)
        .unwrap_or(DEFAULT_MIN_PAYOUT);
    let available: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount), 0) FROM commissions
         WHERE site_id = ? AND affiliate_id = ? AND status = 'approved' AND payout_id IS NULL",
    )
    .bind(site_id)
    .bind(affiliate_id)
    .fetch_one(&mut *tx)
    .await?;
    if available <= 0 || available < min {
        return Err(invalid(
            "amount",
            "below_min_payout",
            &format!("available balance {available} is below the minimum payout {min}"),
        ));
    }
    let id = new_id("pay");
    sqlx::query(
        "INSERT INTO payouts (id, site_id, affiliate_id, amount, destination_enc, status, requested_at)
         VALUES (?, ?, ?, ?, ?, 'requested', ?)",
    )
    .bind(&id)
    .bind(site_id)
    .bind(affiliate_id)
    .bind(available)
    .bind(&enc)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE commissions SET payout_id = ?, updated_at = ?
         WHERE site_id = ? AND affiliate_id = ? AND status = 'approved' AND payout_id IS NULL",
    )
    .bind(&id)
    .bind(now)
    .bind(site_id)
    .bind(affiliate_id)
    .execute(&mut *tx)
    .await?;
    audit_tx(
        &mut tx,
        None,
        Some(site_id),
        &tular_core::Actor::Affiliate(affiliate_id.to_string()),
        "payout.request",
        Some(&id),
        serde_json::json!({ "amount": available }),
    )
    .await?;
    let row = load(&mut *tx, site_id, &id).await?;
    tx.commit().await?;
    Ok(dto(row, Some(secrets)))
}

async fn list_inner(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<PayoutStatus>,
    limit: i64,
    cursor: Option<&str>,
    secrets: Option<&Secrets>,
) -> Result<Page<Payout>> {
    let limit = limit.clamp(1, 200);
    let cur = decode_cursor(cursor);
    let mut sql = format!("{PAYOUT_SELECT} WHERE p.site_id = ?");
    if status.is_some() {
        sql.push_str(" AND p.status = ?");
    }
    if cur.is_some() {
        sql.push_str(" AND (p.requested_at < ? OR (p.requested_at = ? AND p.id < ?))");
    }
    sql.push_str(" ORDER BY p.requested_at DESC, p.id DESC LIMIT ?");
    let mut q = sqlx::query_as::<_, PayoutRow>(sqlx::AssertSqlSafe(sql)).bind(&ctx.site.id);
    if let Some(s) = status {
        q = q.bind(s);
    }
    if let Some((ts, id)) = &cur {
        q = q.bind(*ts).bind(*ts).bind(id.clone());
    }
    let mut rows = q.bind(limit + 1).fetch_all(&db.read).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last().map(|r| encode_cursor(r.requested_at, &r.id))
    } else {
        None
    };
    Ok(Page::new(
        rows.into_iter().map(|r| dto(r, secrets)).collect(),
        next,
    ))
}

/// `destination` is `None` here (no key available); use `list_with_destination` for owner views.
pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<PayoutStatus>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Payout>> {
    list_inner(db, ctx, status, limit, cursor, None).await
}

/// Owner view: like `list` but with the decrypted destination.
pub async fn list_with_destination(
    db: &Db,
    secrets: &Secrets,
    ctx: &SiteCtx,
    status: Option<PayoutStatus>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Payout>> {
    list_inner(db, ctx, status, limit, cursor, Some(secrets)).await
}

/// Owner view of one payout with the decrypted destination.
pub async fn get_with_destination(
    db: &Db,
    secrets: &Secrets,
    ctx: &SiteCtx,
    id: &str,
) -> Result<Payout> {
    let row = load(&db.read, &ctx.site.id, id).await?;
    Ok(dto(row, Some(secrets)))
}

/// Commissions in the payout become `paid`; enqueues `payout_paid_email` + webhook `payout.paid`.
pub async fn mark_paid(db: &Db, ctx: &SiteCtx, id: &str, note: &str) -> Result<Payout> {
    let now = time::now();
    let mut tx = db.write.begin().await?;
    let row = load(&mut *tx, &ctx.site.id, id).await?;
    if row.status != PayoutStatus::Requested {
        return Err(Error::Conflict("payout is already decided".into()));
    }
    sqlx::query(
        "UPDATE payouts SET status = 'paid', note = ?, decided_at = ? WHERE id = ? AND site_id = ?",
    )
    .bind(note.trim())
    .bind(now)
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE commissions SET status = 'paid', updated_at = ? WHERE payout_id = ? AND site_id = ?",
    )
    .bind(now)
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    let aff = affiliates::load_row(&mut *tx, &ctx.site.id, &row.affiliate_id).await?;
    if let Some(email) = &aff.email {
        let exp = u32::try_from(ctx.site.currency_exponent).unwrap_or(0);
        jobs::enqueue(
            &mut tx,
            "send_email",
            Some(&ctx.site.id),
            serde_json::json!({
                "to": email,
                "kind": "payout_paid_email",
                "site_id": ctx.site.id,
                "vars": {
                    "nama": aff.name,
                    "jumlah": tular_core::i18n::fmt_money(ctx.site.locale, row.amount, &ctx.site.currency, exp),
                    "situs": ctx.site.name,
                    "produk": ctx.site.name,
                },
            }),
            now,
        )
        .await?;
    }
    webhooks::emit(
        &mut tx,
        &ctx.site.id,
        "payout.paid",
        serde_json::json!({
            "payout_id": id,
            "affiliate_id": row.affiliate_id,
            "amount": row.amount,
        }),
    )
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "payout.mark_paid",
        Some(id),
        serde_json::json!({ "amount": row.amount }),
    )
    .await?;
    let fresh = load(&mut *tx, &ctx.site.id, id).await?;
    tx.commit().await?;
    Ok(dto(fresh, None))
}

/// Commissions go back to `approved` with `payout_id` NULL.
pub async fn reject(db: &Db, ctx: &SiteCtx, id: &str, note: &str) -> Result<Payout> {
    let now = time::now();
    let mut tx = db.write.begin().await?;
    let row = load(&mut *tx, &ctx.site.id, id).await?;
    if row.status != PayoutStatus::Requested {
        return Err(Error::Conflict("payout is already decided".into()));
    }
    sqlx::query("UPDATE payouts SET status = 'rejected', note = ?, decided_at = ? WHERE id = ? AND site_id = ?")
        .bind(note.trim())
        .bind(now)
        .bind(id)
        .bind(&ctx.site.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE commissions SET payout_id = NULL, updated_at = ?
         WHERE payout_id = ? AND site_id = ? AND status = 'approved'",
    )
    .bind(now)
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "payout.reject",
        Some(id),
        serde_json::json!({}),
    )
    .await?;
    let fresh = load(&mut *tx, &ctx.site.id, id).await?;
    tx.commit().await?;
    Ok(dto(fresh, None))
}

pub async fn list_for_affiliate(db: &Db, site_id: &str, affiliate_id: &str) -> Result<Vec<Payout>> {
    let rows = sqlx::query_as::<_, PayoutRow>(sqlx::AssertSqlSafe(format!(
        "{PAYOUT_SELECT} WHERE p.site_id = ? AND p.affiliate_id = ? ORDER BY p.requested_at DESC, p.id DESC"
    )))
    .bind(site_id)
    .bind(affiliate_id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().map(|r| dto(r, None)).collect())
}
