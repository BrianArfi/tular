use crate::types::*;
use std::collections::BTreeMap;
use tular_core::{Db, Result, SiteCtx, time};

const MAX_DAYS: i64 = 400;

/// `from`/`to` are unix seconds (UTC), both inclusive. Revenue, orders, discounts, clicks,
/// top affiliates, promo usage and the daily series are limited to the range; commission
/// and payout figures are the current outstanding totals of the site.
pub async fn overview(db: &Db, ctx: &SiteCtx, from: i64, to: i64) -> Result<Overview> {
    let site_id = &ctx.site.id;
    let (orders, revenue, discount_total): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(amount_paid), 0), COALESCE(SUM(discount_total), 0)
         FROM conversions WHERE site_id = ? AND status = 'completed' AND occurred_at BETWEEN ? AND ?",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_one(&db.read)
    .await?;
    let (clicks, unique_clicks): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT visitor_hash) FROM clicks WHERE site_id = ? AND ts BETWEEN ? AND ?",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_one(&db.read)
    .await?;
    let sums: Vec<(String, i64)> = sqlx::query_as(
        "SELECT status, COALESCE(SUM(amount), 0) FROM commissions WHERE site_id = ? GROUP BY status",
    )
    .bind(site_id)
    .fetch_all(&db.read)
    .await?;
    let sum_of = |s: &str| {
        sums.iter()
            .find(|(k, _)| k == s)
            .map(|(_, v)| *v)
            .unwrap_or(0)
    };
    let payouts_requested: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount), 0) FROM payouts WHERE site_id = ? AND status = 'requested'",
    )
    .bind(site_id)
    .fetch_one(&db.read)
    .await?;

    let top: Vec<(String, String, Option<String>, i64, i64, i64)> = sqlx::query_as(
        "SELECT a.id, a.name,
           (SELECT code FROM codes WHERE affiliate_id = a.id AND kind = 'affiliate' ORDER BY created_at, id LIMIT 1),
           COUNT(v.id), COALESCE(SUM(v.amount_paid), 0),
           COALESCE((SELECT SUM(c.amount) FROM commissions c
              WHERE c.affiliate_id = a.id AND c.site_id = ?1 AND c.status <> 'reversed' AND c.kind = 'commission'
                AND c.conversion_id IN (SELECT id FROM conversions WHERE site_id = ?1 AND status = 'completed'
                                        AND occurred_at BETWEEN ?2 AND ?3)), 0)
         FROM conversions v JOIN affiliates a ON a.id = v.affiliate_id
         WHERE v.site_id = ?1 AND v.status = 'completed' AND v.occurred_at BETWEEN ?2 AND ?3
         GROUP BY a.id ORDER BY 5 DESC, 4 DESC, a.id LIMIT 5",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_all(&db.read)
    .await?;

    let promo_rows: Vec<(String, String, Option<i64>, i64, i64, i64)> = sqlx::query_as(
        "SELECT p.id, p.name, p.slots_total, p.slots_used,
           (SELECT COUNT(*) FROM conversion_promos cp JOIN conversions v ON v.id = cp.conversion_id
              WHERE cp.promo_id = p.id AND v.site_id = ?1 AND v.status = 'completed' AND v.occurred_at BETWEEN ?2 AND ?3),
           (SELECT COALESCE(SUM(cp.amount), 0) FROM conversion_promos cp JOIN conversions v ON v.id = cp.conversion_id
              WHERE cp.promo_id = p.id AND v.site_id = ?1 AND v.status = 'completed' AND v.occurred_at BETWEEN ?2 AND ?3)
         FROM promos p WHERE p.site_id = ?1 AND p.status <> 'archived'
         ORDER BY 5 DESC, p.created_at, p.id LIMIT 10",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_all(&db.read)
    .await?;

    let conv_days: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT strftime('%Y-%m-%d', occurred_at, 'unixepoch'), COALESCE(SUM(amount_paid), 0), COUNT(*)
         FROM conversions WHERE site_id = ? AND status = 'completed' AND occurred_at BETWEEN ? AND ?
         GROUP BY 1",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_all(&db.read)
    .await?;
    let click_days: Vec<(String, i64)> = sqlx::query_as(
        "SELECT strftime('%Y-%m-%d', ts, 'unixepoch'), COUNT(*)
         FROM clicks WHERE site_id = ? AND ts BETWEEN ? AND ? GROUP BY 1",
    )
    .bind(site_id)
    .bind(from)
    .bind(to)
    .fetch_all(&db.read)
    .await?;
    let mut by_day: BTreeMap<String, DailyPoint> = BTreeMap::new();
    let mut day = from - from.rem_euclid(86_400);
    let mut n = 0;
    while day <= to && n < MAX_DAYS {
        let key = time::day_key(day);
        by_day.insert(
            key.clone(),
            DailyPoint {
                day: key,
                revenue: 0,
                orders: 0,
                clicks: 0,
            },
        );
        day += 86_400;
        n += 1;
    }
    for (d, rev, ord) in conv_days {
        if let Some(p) = by_day.get_mut(&d) {
            p.revenue = rev;
            p.orders = ord;
        }
    }
    for (d, c) in click_days {
        if let Some(p) = by_day.get_mut(&d) {
            p.clicks = c;
        }
    }

    Ok(Overview {
        from: time::to_rfc3339(from),
        to: time::to_rfc3339(to),
        revenue,
        orders,
        discount_total,
        clicks,
        unique_clicks,
        conversion_rate_bp: if unique_clicks > 0 {
            (orders * 10_000 / unique_clicks).min(10_000)
        } else {
            0
        },
        commissions_pending: sum_of("pending"),
        commissions_approved: sum_of("approved"),
        commissions_paid: sum_of("paid"),
        payouts_requested,
        top_affiliates: top
            .into_iter()
            .map(
                |(id, name, code, orders, revenue, commission)| TopAffiliate {
                    id,
                    name,
                    code: code.unwrap_or_default(),
                    orders,
                    revenue,
                    commission,
                },
            )
            .collect(),
        promos: promo_rows
            .into_iter()
            .map(|(id, name, total, used, uses, discount)| PromoUsage {
                id,
                name,
                uses,
                discount_total: discount,
                slots_remaining: total.map(|t| (t - used).max(0)),
            })
            .collect(),
        daily: by_day.into_values().collect(),
    })
}
