use crate::{
    types::*,
    util::{decode_cursor, encode_cursor},
    webhooks,
};
use sqlx::SqliteExecutor;
use std::collections::BTreeMap;
use tular_core::{Db, Page, Result, SiteCtx, time};

#[derive(Debug, sqlx::FromRow)]
pub(crate) struct CommRow {
    id: String,
    conversion_id: Option<String>,
    affiliate_id: String,
    affiliate_name: String,
    level: i64,
    kind: CommissionKind,
    amount: i64,
    status: CommissionStatus,
    approve_at: i64,
    payout_id: Option<String>,
    created_at: i64,
}

impl From<CommRow> for Commission {
    fn from(r: CommRow) -> Self {
        Commission {
            id: r.id,
            conversion_id: r.conversion_id,
            affiliate_id: r.affiliate_id,
            affiliate_name: r.affiliate_name,
            level: r.level,
            kind: r.kind,
            amount: r.amount,
            status: r.status,
            approve_at: time::to_rfc3339(r.approve_at),
            payout_id: r.payout_id,
            created_at: time::to_rfc3339(r.created_at),
        }
    }
}

pub(crate) const COMM_SELECT: &str =
    "SELECT c.id, c.conversion_id, c.affiliate_id, a.name AS affiliate_name,
    c.level, c.kind, c.amount, c.status, c.approve_at, c.payout_id, c.created_at
    FROM commissions c JOIN affiliates a ON a.id = c.affiliate_id";

pub(crate) async fn for_conversion<'e, E: SqliteExecutor<'e>>(
    ex: E,
    site_id: &str,
    conversion_id: &str,
) -> Result<Vec<Commission>> {
    let rows = sqlx::query_as::<_, CommRow>(sqlx::AssertSqlSafe(format!(
        "{COMM_SELECT} WHERE c.site_id = ? AND c.conversion_id = ? ORDER BY c.created_at, c.level, c.id"
    )))
    .bind(site_id)
    .bind(conversion_id)
    .fetch_all(ex)
    .await?;
    Ok(rows.into_iter().map(Commission::from).collect())
}

/// `pending` commissions whose `approve_at <= now` become `approved`. Returns how many.
/// Emits one `commission.approved` webhook per affiliate batch.
pub async fn approve_due(db: &Db, now: i64) -> Result<u64> {
    let mut tx = db.write.begin().await?;
    let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
        "UPDATE commissions SET status = 'approved', updated_at = ?
         WHERE status = 'pending' AND approve_at <= ?
         RETURNING id, site_id, affiliate_id, amount",
    )
    .bind(now)
    .bind(now)
    .fetch_all(&mut *tx)
    .await?;
    let n = rows.len() as u64;
    let mut batches: BTreeMap<(String, String), (Vec<String>, i64)> = BTreeMap::new();
    for (id, site_id, aff, amount) in rows {
        let e = batches.entry((site_id, aff)).or_default();
        e.0.push(id);
        e.1 += amount;
    }
    for ((site_id, aff), (ids, amount)) in batches {
        webhooks::emit(
            &mut tx,
            &site_id,
            "commission.approved",
            serde_json::json!({
                "affiliate_id": aff,
                "count": ids.len(),
                "amount": amount,
                "commission_ids": ids,
            }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(n)
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    filter: CommissionFilter,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Commission>> {
    let limit = limit.clamp(1, 200);
    let cur = decode_cursor(cursor);
    let mut sql = format!("{COMM_SELECT} WHERE c.site_id = ?");
    if filter.status.is_some() {
        sql.push_str(" AND c.status = ?");
    }
    if filter.affiliate_id.is_some() {
        sql.push_str(" AND c.affiliate_id = ?");
    }
    if filter.conversion_id.is_some() {
        sql.push_str(" AND c.conversion_id = ?");
    }
    if cur.is_some() {
        sql.push_str(" AND (c.created_at < ? OR (c.created_at = ? AND c.id < ?))");
    }
    sql.push_str(" ORDER BY c.created_at DESC, c.id DESC LIMIT ?");
    let mut q = sqlx::query_as::<_, CommRow>(sqlx::AssertSqlSafe(sql)).bind(&ctx.site.id);
    if let Some(s) = filter.status {
        q = q.bind(s);
    }
    if let Some(a) = &filter.affiliate_id {
        q = q.bind(a.clone());
    }
    if let Some(c) = &filter.conversion_id {
        q = q.bind(c.clone());
    }
    if let Some((ts, id)) = &cur {
        q = q.bind(*ts).bind(*ts).bind(id.clone());
    }
    let mut rows = q.bind(limit + 1).fetch_all(&db.read).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last().map(|r| encode_cursor(r.created_at, &r.id))
    } else {
        None
    };
    Ok(Page::new(
        rows.into_iter().map(Commission::from).collect(),
        next,
    ))
}
