use crate::types::*;
use sqlx::{Row, SqliteConnection, SqliteExecutor, sqlite::SqliteRow};
use tular_core::{
    Config, Db, Error, Page, Result, SiteCtx, audit,
    crypto::random_code,
    ids::new_id,
    invalid,
    limits::{self, LimitKind},
    page::clamp_limit,
    time,
};

/// Trim, uppercase and validate a hand-written code (A-Z 0-9 `_` `-`, 3..=32 chars).
pub(crate) fn normalize_code(raw: &str) -> Result<String> {
    let code = raw.trim().to_uppercase();
    let ok = (3..=32).contains(&code.len())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !ok {
        return Err(invalid(
            "code",
            "invalid_code",
            "code must be 3-32 characters: letters, digits, '_' or '-'",
        ));
    }
    Ok(code)
}

/// Insert one promo code; a duplicate code of the site is a Conflict.
pub(crate) async fn insert_one(
    conn: &mut SqliteConnection,
    site_id: &str,
    promo_id: &str,
    code: &str,
    max_uses: Option<i64>,
    now: i64,
) -> Result<CodeRow> {
    let row = sqlx::query_as::<_, CodeRow>(
        "INSERT INTO codes (id, site_id, code, kind, promo_id, max_uses, created_at)
         VALUES (?, ?, ?, 'promo', ?, ?, ?)
         ON CONFLICT (site_id, code) DO NOTHING
         RETURNING *",
    )
    .bind(new_id("cod"))
    .bind(site_id)
    .bind(code)
    .bind(promo_id)
    .bind(max_uses)
    .bind(now)
    .fetch_optional(&mut *conn)
    .await?;
    row.ok_or_else(|| Error::Conflict(format!("code {code} already exists")))
}

pub async fn create(db: &Db, cfg: &Config, ctx: &SiteCtx, input: NewCodes) -> Result<Vec<Code>> {
    let count = input.count.unwrap_or(1);
    if !(1..=1000).contains(&count) {
        return Err(invalid("count", "invalid_count", "count must be 1..=1000"));
    }
    if matches!(input.max_uses, Some(m) if m <= 0) {
        return Err(invalid("max_uses", "invalid_value", "max_uses must be > 0"));
    }
    if count > 1 {
        limits::check(db, cfg, &ctx.account, LimitKind::BulkCodes).await?;
        if input.code.is_some() {
            return Err(invalid(
                "code",
                "code_with_count",
                "a custom code can only be created one at a time",
            ));
        }
    }
    let explicit = input.code.as_deref().map(normalize_code).transpose()?;
    let prefix: String = input
        .prefix
        .as_deref()
        .unwrap_or("")
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();

    let now = time::now();
    let mut tx = db.write.begin().await?;
    let promo = crate::promos::fetch_row(&mut tx, &ctx.site.id, &input.promo_id).await?;
    if promo.kind != PromoKind::Code {
        return Err(invalid(
            "promo_id",
            "promo_not_code_kind",
            "codes can only be attached to promos of kind=code",
        ));
    }
    let mut out = Vec::with_capacity(count as usize);
    if let Some(code) = explicit {
        out.push(insert_one(&mut tx, &ctx.site.id, &promo.id, &code, input.max_uses, now).await?);
    } else {
        for _ in 0..count {
            let mut made = None;
            for _ in 0..30 {
                let code = format!("{prefix}{}", random_code(6));
                let row = sqlx::query_as::<_, CodeRow>(
                    "INSERT INTO codes (id, site_id, code, kind, promo_id, max_uses, created_at)
                     VALUES (?, ?, ?, 'promo', ?, ?, ?)
                     ON CONFLICT (site_id, code) DO NOTHING
                     RETURNING *",
                )
                .bind(new_id("cod"))
                .bind(&ctx.site.id)
                .bind(&code)
                .bind(&promo.id)
                .bind(input.max_uses)
                .bind(now)
                .fetch_optional(&mut *tx)
                .await?;
                if row.is_some() {
                    made = row;
                    break;
                }
            }
            out.push(made.ok_or_else(|| anyhow::anyhow!("could not generate a unique code"))?);
        }
    }
    tx.commit().await?;
    audit::log(
        db,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "code.create",
        Some(&input.promo_id),
        serde_json::json!({"count": out.len()}),
    )
    .await?;
    Ok(out.into_iter().map(Code::from).collect())
}

/// Lists codes of the site ordered by id; `cursor` is the last id of the previous page.
pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    promo_id: Option<&str>,
    kind: Option<CodeKind>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Code>> {
    let limit = clamp_limit(Some(limit));
    let kind = kind.map(|k| k.as_str());
    let mut rows = sqlx::query_as::<_, CodeRow>(
        "SELECT * FROM codes WHERE site_id = ?
           AND (? IS NULL OR promo_id = ?) AND (? IS NULL OR kind = ?)
           AND (? IS NULL OR id > ?)
         ORDER BY id LIMIT ?",
    )
    .bind(&ctx.site.id)
    .bind(promo_id)
    .bind(promo_id)
    .bind(kind)
    .bind(kind)
    .bind(cursor)
    .bind(cursor)
    .bind(limit + 1)
    .fetch_all(&db.read)
    .await?;
    let next = if rows.len() as i64 > limit {
        rows.truncate(limit as usize);
        rows.last().map(|r| r.id.clone())
    } else {
        None
    };
    Ok(Page::new(rows.into_iter().map(Code::from).collect(), next))
}

pub async fn set_status(db: &Db, ctx: &SiteCtx, id: &str, status: CodeStatus) -> Result<Code> {
    let row = sqlx::query_as::<_, CodeRow>(
        "UPDATE codes SET status = ? WHERE id = ? AND site_id = ? RETURNING *",
    )
    .bind(status.as_str())
    .bind(id)
    .bind(&ctx.site.id)
    .fetch_optional(&db.write)
    .await?
    .ok_or(Error::NotFound)?;
    Ok(row.into())
}

/// Uppercase first-name letters (A-Z, max 6) + 3 random chars; retries on collision.
/// Empty or non-latin names get 7 random chars. Runs on the caller's connection so it
/// can be part of the caller's transaction.
pub async fn create_affiliate_code(
    conn: &mut SqliteConnection,
    site_id: &str,
    affiliate_id: &str,
    name_hint: &str,
) -> Result<Code> {
    let letters: String = name_hint
        .split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(6)
        .collect::<String>()
        .to_ascii_uppercase();
    let now = time::now();
    let mut extra = 0usize;
    for attempt in 0..40 {
        // After a few collisions, make the random tail longer.
        if attempt > 0 && attempt % 5 == 0 {
            extra += 1;
        }
        let code = if letters.is_empty() {
            random_code(7 + extra)
        } else {
            format!("{letters}{}", random_code(3 + extra))
        };
        let row = sqlx::query_as::<_, CodeRow>(
            "INSERT INTO codes (id, site_id, code, kind, affiliate_id, created_at)
             VALUES (?, ?, ?, 'affiliate', ?, ?)
             ON CONFLICT (site_id, code) DO NOTHING
             RETURNING *",
        )
        .bind(new_id("cod"))
        .bind(site_id)
        .bind(&code)
        .bind(affiliate_id)
        .bind(now)
        .fetch_optional(&mut *conn)
        .await?;
        if let Some(row) = row {
            return Ok(row.into());
        }
    }
    Err(anyhow::anyhow!("could not generate a unique affiliate code").into())
}

fn promo_from_row(row: &SqliteRow) -> Result<Option<PromoRow>> {
    let id: Option<String> = row.try_get("p_id")?;
    let Some(id) = id else {
        return Ok(None);
    };
    let skus: String = row.try_get("p_product_skus")?;
    Ok(Some(PromoRow {
        id,
        site_id: row.try_get("p_site_id")?,
        name: row.try_get("p_name")?,
        kind: row.try_get("p_kind")?,
        discount_type: row.try_get("p_discount_type")?,
        value: row.try_get("p_value")?,
        max_discount: row.try_get("p_max_discount")?,
        min_subtotal: row.try_get("p_min_subtotal")?,
        starts_at: row.try_get("p_starts_at")?,
        ends_at: row.try_get("p_ends_at")?,
        slots_total: row.try_get("p_slots_total")?,
        slots_used: row.try_get("p_slots_used")?,
        per_customer_limit: row.try_get("p_per_customer_limit")?,
        product_skus: serde_json::from_str(&skus)?,
        stackable: row.try_get("p_stackable")?,
        priority: row.try_get("p_priority")?,
        status: row.try_get("p_status")?,
        created_at: row.try_get("p_created_at")?,
        updated_at: row.try_get("p_updated_at")?,
    }))
}

/// Look up a code of this site (input is trimmed and uppercased). Works on a pool or a
/// connection/transaction. `None` when the code does not exist on this site.
pub async fn resolve<'e, E>(ex: E, site_id: &str, raw_code: &str) -> Result<Option<ResolvedCode>>
where
    E: SqliteExecutor<'e>,
{
    let code = raw_code.trim().to_uppercase();
    if code.is_empty() {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT c.*,
                p.id AS p_id, p.site_id AS p_site_id, p.name AS p_name, p.kind AS p_kind,
                p.discount_type AS p_discount_type, p.value AS p_value,
                p.max_discount AS p_max_discount, p.min_subtotal AS p_min_subtotal,
                p.starts_at AS p_starts_at, p.ends_at AS p_ends_at,
                p.slots_total AS p_slots_total, p.slots_used AS p_slots_used,
                p.per_customer_limit AS p_per_customer_limit, p.product_skus AS p_product_skus,
                p.stackable AS p_stackable, p.priority AS p_priority, p.status AS p_status,
                p.created_at AS p_created_at, p.updated_at AS p_updated_at
         FROM codes c
         LEFT JOIN promos p ON p.id = c.promo_id AND p.site_id = c.site_id
         WHERE c.site_id = ? AND c.code = ?",
    )
    .bind(site_id)
    .bind(&code)
    .fetch_optional(ex)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let code_row = <CodeRow as sqlx::FromRow<SqliteRow>>::from_row(&row)?;
    let promo = promo_from_row(&row)?;
    let affiliate_id = code_row.affiliate_id.clone();
    Ok(Some(ResolvedCode {
        code: code_row.into(),
        promo,
        affiliate_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tular_core::{
        Plan,
        testing::{seed, test_db},
    };

    async fn insert_affiliate(db: &Db, site_id: &str, id: &str, n: i64) {
        sqlx::query(
            "INSERT INTO affiliates (id, site_id, portal_token_hash, share_token, created_at)
             VALUES (?, ?, ?, ?, 0)",
        )
        .bind(id)
        .bind(site_id)
        .bind(format!("h{n}{id}"))
        .bind(format!("s{n}{id}"))
        .execute(&db.write)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn affiliate_code_shape_and_collisions() {
        let (db, _d) = test_db().await;
        let (_, site, _) = seed(&db, Plan::Free).await;
        let mut conn = db.write.acquire().await.unwrap();
        let mut seen = std::collections::HashSet::new();
        for i in 0..30 {
            let id = format!("aff_{i}");
            sqlx::query(
                "INSERT INTO affiliates (id, site_id, portal_token_hash, share_token, created_at)
                 VALUES (?, ?, ?, ?, 0)",
            )
            .bind(&id)
            .bind(&site.id)
            .bind(format!("h{i}"))
            .bind(format!("s{i}"))
            .execute(&mut *conn)
            .await
            .unwrap();
            let c = create_affiliate_code(&mut conn, &site.id, &id, "Budi Santoso")
                .await
                .unwrap();
            assert!(c.code.starts_with("BUDI"), "{}", c.code);
            assert_eq!(c.code.len(), 7);
            assert_eq!(c.kind, CodeKind::Affiliate);
            assert_eq!(c.affiliate_id.as_deref(), Some(id.as_str()));
            assert!(seen.insert(c.code));
        }
        sqlx::query(
            "INSERT INTO affiliates (id, site_id, portal_token_hash, share_token, created_at)
             VALUES ('aff_x', ?, 'hx', 'sx', 0)",
        )
        .bind(&site.id)
        .execute(&mut *conn)
        .await
        .unwrap();
        let long = create_affiliate_code(&mut conn, &site.id, "aff_x", "Bartholomeus")
            .await
            .unwrap();
        assert!(long.code.starts_with("BARTHO") && long.code.len() == 9);
        let empty = create_affiliate_code(&mut conn, &site.id, "aff_x", "  ")
            .await
            .unwrap();
        assert_eq!(empty.code.len(), 7);
        let nonlatin = create_affiliate_code(&mut conn, &site.id, "aff_x", "Ångström")
            .await
            .unwrap();
        assert!(nonlatin.code.starts_with("NGSTR"));
    }

    #[tokio::test]
    async fn resolve_is_case_insensitive_and_site_scoped() {
        let (db, _d) = test_db().await;
        let (_, site_a, _) = seed(&db, Plan::Free).await;
        let (_, site_b, _) = seed(&db, Plan::Free).await;
        insert_affiliate(&db, &site_a.id, "aff_a", 1).await;
        let mut conn = db.write.acquire().await.unwrap();
        let c = create_affiliate_code(&mut conn, &site_a.id, "aff_a", "Siti")
            .await
            .unwrap();
        drop(conn);

        let lower = format!("  {} ", c.code.to_lowercase());
        let r = resolve(&db.read, &site_a.id, &lower)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.code.id, c.id);
        assert_eq!(r.affiliate_id.as_deref(), Some("aff_a"));
        assert!(r.promo.is_none());

        // other site, unknown and empty codes
        assert!(
            resolve(&db.read, &site_b.id, &c.code)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            resolve(&db.read, &site_a.id, "NOPE")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            resolve(&db.read, &site_a.id, "   ")
                .await
                .unwrap()
                .is_none()
        );

        // promo code resolves with its promo row, also through a transaction
        let now = time::now();
        sqlx::query(
            "INSERT INTO promos (id, site_id, name, kind, discount_type, value, slots_total, product_skus, created_at, updated_at)
             VALUES ('prm_1', ?, 'Komunitas', 'code', 'percent', 1000, 50, '[\"A\",\"B\"]', ?, ?)",
        )
        .bind(&site_a.id)
        .bind(now)
        .bind(now)
        .execute(&db.write)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO codes (id, site_id, code, kind, promo_id, max_uses, created_at)
             VALUES ('cod_1', ?, 'KOMUNITAS10', 'promo', 'prm_1', 5, ?)",
        )
        .bind(&site_a.id)
        .bind(now)
        .execute(&db.write)
        .await
        .unwrap();
        let mut tx = db.write.begin().await.unwrap();
        let r = resolve(&mut *tx, &site_a.id, "komunitas10")
            .await
            .unwrap()
            .unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(r.code.kind, CodeKind::Promo);
        assert_eq!(r.code.max_uses, Some(5));
        let p = r.promo.unwrap();
        assert_eq!(p.id, "prm_1");
        assert_eq!(p.kind, PromoKind::Code);
        assert_eq!(p.discount_type, DiscountType::Percent);
        assert_eq!(p.value, 1000);
        assert_eq!(p.slots_total, Some(50));
        assert_eq!(p.product_skus, vec!["A", "B"]);
        assert!(p.stackable);
        assert_eq!(p.status, PromoStatus::Active);
    }
}
