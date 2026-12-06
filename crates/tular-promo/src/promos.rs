//! Promo CRUD, slots and stats.
use crate::{codes, types::*};
use serde_json::json;
use sqlx::SqliteConnection;
use tular_core::{
    Config, Db, Error, Result, SiteCtx, audit,
    ids::new_id,
    invalid,
    limits::{self, LimitKind},
    time,
};

pub(crate) async fn fetch_row(
    conn: &mut SqliteConnection,
    site_id: &str,
    id: &str,
) -> Result<PromoRow> {
    sqlx::query_as::<_, PromoRow>("SELECT * FROM promos WHERE id = ? AND site_id = ?")
        .bind(id)
        .bind(site_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(Error::NotFound)
}

/// Held, unexpired reservations of a promo. A quote with `own_ref` as checkout_ref is skipped.
pub(crate) async fn active_holds(
    conn: &mut SqliteConnection,
    site_id: &str,
    promo_id: &str,
    now: i64,
    own_ref: Option<&str>,
) -> Result<i64> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM quote_promos qp JOIN quotes q ON q.id = qp.quote_id
         WHERE qp.promo_id = ? AND q.site_id = ? AND q.status = 'held' AND q.expires_at > ?
           AND COALESCE(q.checkout_ref = ?, 0) = 0",
    )
    .bind(promo_id)
    .bind(site_id)
    .bind(now)
    .bind(own_ref)
    .fetch_one(&mut *conn)
    .await?;
    Ok(n)
}

fn slots_of(row: &PromoRow, held: i64) -> Slots {
    Slots {
        promo_id: row.id.clone(),
        name: row.name.clone(),
        slots_total: row.slots_total,
        slots_used: row.slots_used,
        slots_held: held,
        remaining: row.slots_total.map(|t| (t - row.slots_used - held).max(0)),
        status: row.status,
        ends_at: row.ends_at.map(time::to_rfc3339),
    }
}

pub(crate) fn slots_from(row: &PromoRow, held: i64) -> Slots {
    slots_of(row, held)
}

async fn build(conn: &mut SqliteConnection, row: PromoRow, now: i64) -> Result<Promo> {
    let held = active_holds(conn, &row.site_id, &row.id, now, None).await?;
    let codes: Vec<String> = sqlx::query_scalar(
        "SELECT code FROM codes WHERE site_id = ? AND promo_id = ? AND kind = 'promo'
         ORDER BY created_at, code LIMIT 20",
    )
    .bind(&row.site_id)
    .bind(&row.id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Promo {
        slots_held: held,
        slots_remaining: row.slots_total.map(|t| (t - row.slots_used - held).max(0)),
        id: row.id,
        site_id: row.site_id,
        name: row.name,
        kind: row.kind,
        discount_type: row.discount_type,
        value: row.value,
        max_discount: row.max_discount,
        min_subtotal: row.min_subtotal,
        starts_at: row.starts_at.map(time::to_rfc3339),
        ends_at: row.ends_at.map(time::to_rfc3339),
        slots_total: row.slots_total,
        slots_used: row.slots_used,
        per_customer_limit: row.per_customer_limit,
        product_skus: row.product_skus,
        stackable: row.stackable,
        priority: row.priority,
        status: row.status,
        codes,
        created_at: time::to_rfc3339(row.created_at),
        updated_at: time::to_rfc3339(row.updated_at),
    })
}

fn parse_time(field: &str, s: &str) -> Result<i64> {
    time::parse_rfc3339(s)
        .map_err(|_| invalid(field, "invalid_time", "expected an RFC 3339 timestamp"))
}

struct Fields {
    name: String,
    kind: PromoKind,
    discount_type: DiscountType,
    value: i64,
    max_discount: Option<i64>,
    min_subtotal: i64,
    starts_at: Option<i64>,
    ends_at: Option<i64>,
    slots_total: Option<i64>,
    per_customer_limit: Option<i64>,
    product_skus: Vec<String>,
    stackable: bool,
    priority: i64,
    status: PromoStatus,
}

fn validate(f: &mut Fields, slots_used: i64) -> Result<()> {
    f.name = f.name.trim().to_string();
    if f.name.is_empty() || f.name.len() > 120 {
        return Err(invalid(
            "name",
            "invalid_name",
            "name must be 1-120 characters",
        ));
    }
    if f.value < 0 {
        return Err(invalid("value", "invalid_value", "value must be >= 0"));
    }
    if f.discount_type == DiscountType::Percent && f.value > 10_000 {
        return Err(invalid(
            "value",
            "invalid_value",
            "percent is in basis points, max 10000",
        ));
    }
    if matches!(f.max_discount, Some(m) if m < 0) {
        return Err(invalid(
            "max_discount",
            "invalid_value",
            "max_discount must be >= 0",
        ));
    }
    if f.min_subtotal < 0 {
        return Err(invalid(
            "min_subtotal",
            "invalid_value",
            "min_subtotal must be >= 0",
        ));
    }
    if let (Some(s), Some(e)) = (f.starts_at, f.ends_at)
        && e <= s
    {
        return Err(invalid(
            "ends_at",
            "invalid_window",
            "ends_at must be after starts_at",
        ));
    }
    if let Some(t) = f.slots_total {
        if t <= 0 {
            return Err(invalid(
                "slots_total",
                "invalid_value",
                "slots_total must be > 0",
            ));
        }
        if t < slots_used {
            return Err(invalid(
                "slots_total",
                "invalid_value",
                "slots_total is below slots already used",
            ));
        }
    }
    if matches!(f.per_customer_limit, Some(l) if l <= 0) {
        return Err(invalid(
            "per_customer_limit",
            "invalid_value",
            "per_customer_limit must be > 0",
        ));
    }
    f.product_skus = f
        .product_skus
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Ok(())
}

pub async fn create(db: &Db, cfg: &Config, ctx: &SiteCtx, input: NewPromo) -> Result<Promo> {
    let mut f = Fields {
        name: input.name,
        kind: input.kind,
        discount_type: input.discount_type,
        value: input.value,
        max_discount: input.max_discount,
        min_subtotal: input.min_subtotal.unwrap_or(0),
        starts_at: input
            .starts_at
            .as_deref()
            .map(|s| parse_time("starts_at", s))
            .transpose()?,
        ends_at: input
            .ends_at
            .as_deref()
            .map(|s| parse_time("ends_at", s))
            .transpose()?,
        slots_total: input.slots_total,
        per_customer_limit: input.per_customer_limit,
        product_skus: input.product_skus.unwrap_or_default(),
        stackable: input.stackable.unwrap_or(true),
        priority: input.priority.unwrap_or(100),
        status: PromoStatus::Active,
    };
    validate(&mut f, 0)?;
    if input.code.is_some() && f.kind != PromoKind::Code {
        return Err(invalid(
            "code",
            "code_needs_code_promo",
            "only promos of kind=code can have a code",
        ));
    }
    limits::check(db, cfg, &ctx.account, LimitKind::ActivePromos).await?;

    let now = time::now();
    let id = new_id("prm");
    let mut tx = db.write.begin().await?;
    sqlx::query(
        "INSERT INTO promos (id, site_id, name, kind, discount_type, value, max_discount, min_subtotal,
           starts_at, ends_at, slots_total, per_customer_limit, product_skus, stackable, priority,
           status, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(&id)
    .bind(&ctx.site.id)
    .bind(&f.name)
    .bind(f.kind.as_str())
    .bind(f.discount_type.as_str())
    .bind(f.value)
    .bind(f.max_discount)
    .bind(f.min_subtotal)
    .bind(f.starts_at)
    .bind(f.ends_at)
    .bind(f.slots_total)
    .bind(f.per_customer_limit)
    .bind(serde_json::to_string(&f.product_skus)?)
    .bind(f.stackable)
    .bind(f.priority)
    .bind(f.status.as_str())
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    if let Some(code) = input.code {
        let code = codes::normalize_code(&code)?;
        codes::insert_one(&mut tx, &ctx.site.id, &id, &code, None, now).await?;
    }
    tx.commit().await?;
    audit::log(
        db,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "promo.create",
        Some(&id),
        json!({"name": f.name}),
    )
    .await?;
    get(db, ctx, &id).await
}

pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Promo> {
    let mut conn = db.read.acquire().await?;
    let row = fetch_row(&mut conn, &ctx.site.id, id).await?;
    build(&mut conn, row, time::now()).await
}

pub async fn list(db: &Db, ctx: &SiteCtx, status: Option<PromoStatus>) -> Result<Vec<Promo>> {
    let mut conn = db.read.acquire().await?;
    let rows = sqlx::query_as::<_, PromoRow>(
        "SELECT * FROM promos WHERE site_id = ? AND (? IS NULL OR status = ?)
         ORDER BY priority, created_at, id",
    )
    .bind(&ctx.site.id)
    .bind(status.map(|s| s.as_str()))
    .bind(status.map(|s| s.as_str()))
    .fetch_all(&mut *conn)
    .await?;
    let now = time::now();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(build(&mut conn, r, now).await?);
    }
    Ok(out)
}

pub async fn update(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    id: &str,
    patch: PromoPatch,
) -> Result<Promo> {
    {
        let mut conn = db.read.acquire().await?;
        let cur = fetch_row(&mut conn, &ctx.site.id, id).await?;
        if patch.status == Some(PromoStatus::Active) && cur.status != PromoStatus::Active {
            limits::check(db, cfg, &ctx.account, LimitKind::ActivePromos).await?;
        }
    }
    let now = time::now();
    let mut tx = db.write.begin().await?;
    let cur = fetch_row(&mut tx, &ctx.site.id, id).await?;
    let mut f = Fields {
        name: patch.name.unwrap_or(cur.name),
        kind: patch.kind.unwrap_or(cur.kind),
        discount_type: patch.discount_type.unwrap_or(cur.discount_type),
        value: patch.value.unwrap_or(cur.value),
        max_discount: patch.max_discount.unwrap_or(cur.max_discount),
        min_subtotal: patch.min_subtotal.unwrap_or(cur.min_subtotal),
        starts_at: match patch.starts_at {
            Some(Some(s)) => Some(parse_time("starts_at", &s)?),
            Some(None) => None,
            None => cur.starts_at,
        },
        ends_at: match patch.ends_at {
            Some(Some(s)) => Some(parse_time("ends_at", &s)?),
            Some(None) => None,
            None => cur.ends_at,
        },
        slots_total: patch.slots_total.unwrap_or(cur.slots_total),
        per_customer_limit: patch.per_customer_limit.unwrap_or(cur.per_customer_limit),
        product_skus: patch.product_skus.unwrap_or(cur.product_skus),
        stackable: patch.stackable.unwrap_or(cur.stackable),
        priority: patch.priority.unwrap_or(cur.priority),
        status: patch.status.unwrap_or(cur.status),
    };
    validate(&mut f, cur.slots_used)?;
    sqlx::query(
        "UPDATE promos SET name=?, kind=?, discount_type=?, value=?, max_discount=?, min_subtotal=?,
           starts_at=?, ends_at=?, slots_total=?, per_customer_limit=?, product_skus=?, stackable=?,
           priority=?, status=?, updated_at=? WHERE id=? AND site_id=?",
    )
    .bind(&f.name)
    .bind(f.kind.as_str())
    .bind(f.discount_type.as_str())
    .bind(f.value)
    .bind(f.max_discount)
    .bind(f.min_subtotal)
    .bind(f.starts_at)
    .bind(f.ends_at)
    .bind(f.slots_total)
    .bind(f.per_customer_limit)
    .bind(serde_json::to_string(&f.product_skus)?)
    .bind(f.stackable)
    .bind(f.priority)
    .bind(f.status.as_str())
    .bind(now)
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit::log(
        db,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "promo.update",
        Some(id),
        json!({}),
    )
    .await?;
    get(db, ctx, id).await
}

pub async fn slots(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Slots> {
    let mut conn = db.read.acquire().await?;
    let row = fetch_row(&mut conn, &ctx.site.id, id).await?;
    let held = active_holds(&mut conn, &ctx.site.id, id, time::now(), None).await?;
    Ok(slots_of(&row, held))
}

pub async fn stats(db: &Db, ctx: &SiteCtx, id: &str) -> Result<PromoStats> {
    let slots = slots(db, ctx, id).await?;
    let (uses, discount_total, revenue): (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(cp.amount), 0), COALESCE(SUM(c.amount_paid), 0)
         FROM conversion_promos cp JOIN conversions c ON c.id = cp.conversion_id
         WHERE cp.promo_id = ? AND c.site_id = ? AND c.status = 'completed'",
    )
    .bind(id)
    .bind(&ctx.site.id)
    .fetch_one(&db.read)
    .await?;
    Ok(PromoStats {
        promo_id: id.to_string(),
        uses,
        discount_total,
        revenue,
        slots,
    })
}
