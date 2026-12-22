use crate::{
    affiliates::{self, AffRow, NewAff},
    commissions, program,
    templates::load_template,
    types::*,
    util::{self, audit_tx, decode_cursor, encode_cursor, normalize_email},
    webhooks,
};
use sqlx::SqliteConnection;
use tular_core::{
    Config, Db, Error, Page, Result, Secrets, SiteCtx,
    ids::new_id,
    invalid, jobs,
    limits::{self, LimitKind},
    phone, time,
};
use tular_promo::{CustomerInput, pricing};

#[derive(Debug, sqlx::FromRow)]
struct ConvRow {
    id: String,
    order_id: String,
    quote_id: Option<String>,
    affiliate_id: Option<String>,
    product_name: String,
    subtotal: i64,
    discount_total: i64,
    amount_paid: i64,
    currency: String,
    status: ConversionStatus,
    source: ConversionSource,
    over_limit: bool,
    occurred_at: i64,
    created_at: i64,
    refunded_at: Option<i64>,
    cu_id: Option<String>,
    cu_name: Option<String>,
    cu_email: Option<String>,
    cu_phone: Option<String>,
    aff_code: Option<String>,
    code_text: Option<String>,
}

const CONV_SELECT: &str = "SELECT v.id, v.order_id, v.quote_id, v.affiliate_id, v.product_name, v.subtotal,
    v.discount_total, v.amount_paid, v.currency, v.status, v.source, v.over_limit, v.occurred_at,
    v.created_at, v.refunded_at,
    cu.id AS cu_id, cu.name AS cu_name, cu.email AS cu_email, cu.phone AS cu_phone,
    (SELECT code FROM codes WHERE affiliate_id = v.affiliate_id AND kind = 'affiliate' ORDER BY created_at, id LIMIT 1) AS aff_code,
    (SELECT code FROM codes WHERE id = v.code_id) AS code_text
    FROM conversions v LEFT JOIN customers cu ON cu.id = v.customer_id";

impl From<ConvRow> for Conversion {
    fn from(r: ConvRow) -> Self {
        Conversion {
            id: r.id,
            order_id: r.order_id,
            quote_id: r.quote_id,
            customer: r.cu_id.map(|id| CustomerPublic {
                id,
                name: r.cu_name.unwrap_or_default(),
                email: r.cu_email,
                phone: r.cu_phone,
            }),
            affiliate_id: r.affiliate_id,
            affiliate_code: r.aff_code,
            code: r.code_text,
            product_name: r.product_name,
            subtotal: r.subtotal,
            discount_total: r.discount_total,
            amount_paid: r.amount_paid,
            currency: r.currency,
            status: r.status,
            source: r.source,
            over_limit: r.over_limit,
            occurred_at: time::to_rfc3339(r.occurred_at),
            created_at: time::to_rfc3339(r.created_at),
            refunded_at: r.refunded_at.map(time::to_rfc3339),
        }
    }
}

async fn load_dto(conn: &mut SqliteConnection, site_id: &str, id: &str) -> Result<Conversion> {
    let row = sqlx::query_as::<_, ConvRow>(sqlx::AssertSqlSafe(format!(
        "{CONV_SELECT} WHERE v.id = ? AND v.site_id = ?"
    )))
    .bind(id)
    .bind(site_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(row.into())
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Cust {
    id: String,
    name: String,
    email: Option<String>,
    phone: Option<String>,
}

async fn upsert_customer(
    conn: &mut SqliteConnection,
    site_id: &str,
    c: &CustomerInput,
    now: i64,
) -> Result<Option<Cust>> {
    let email = match c.email.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => Some(normalize_email(e).ok_or_else(|| {
            invalid(
                "customer.email",
                "invalid_email",
                "customer email is not valid",
            )
        })?),
        None => None,
    };
    let phone = match c.phone.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => Some(phone::normalize(p).ok_or_else(|| {
            invalid(
                "customer.phone",
                "invalid_phone",
                "customer phone is not valid",
            )
        })?),
        None => None,
    };
    if email.is_none() && phone.is_none() {
        return Ok(None);
    }
    let name = c.name.as_deref().map(str::trim).unwrap_or("").to_string();
    let mut found: Option<Cust> = None;
    if let Some(e) = &email {
        found = sqlx::query_as(
            "SELECT id, name, email, phone FROM customers WHERE site_id = ? AND email = ?",
        )
        .bind(site_id)
        .bind(e)
        .fetch_optional(&mut *conn)
        .await?;
    }
    if found.is_none()
        && let Some(p) = &phone
    {
        found = sqlx::query_as(
            "SELECT id, name, email, phone FROM customers WHERE site_id = ? AND phone = ?",
        )
        .bind(site_id)
        .bind(p)
        .fetch_optional(&mut *conn)
        .await?;
    }
    match found {
        Some(mut f) => {
            if f.name.is_empty() && !name.is_empty() {
                f.name = name;
            }
            if f.email.is_none()
                && let Some(e) = &email
            {
                let taken: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM customers WHERE site_id = ? AND email = ?",
                )
                .bind(site_id)
                .bind(e)
                .fetch_one(&mut *conn)
                .await?;
                if taken == 0 {
                    f.email = Some(e.clone());
                }
            }
            if f.phone.is_none()
                && let Some(p) = &phone
            {
                let taken: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM customers WHERE site_id = ? AND phone = ?",
                )
                .bind(site_id)
                .bind(p)
                .fetch_one(&mut *conn)
                .await?;
                if taken == 0 {
                    f.phone = Some(p.clone());
                }
            }
            sqlx::query(
                "UPDATE customers SET name = ?, email = ?, phone = ? WHERE id = ? AND site_id = ?",
            )
            .bind(&f.name)
            .bind(&f.email)
            .bind(&f.phone)
            .bind(&f.id)
            .bind(site_id)
            .execute(&mut *conn)
            .await?;
            Ok(Some(f))
        }
        None => {
            let id = new_id("cus");
            sqlx::query(
                "INSERT INTO customers (id, site_id, email, phone, name, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(site_id)
            .bind(&email)
            .bind(&phone)
            .bind(&name)
            .bind(now)
            .execute(&mut *conn)
            .await?;
            Ok(Some(Cust {
                id,
                name,
                email,
                phone,
            }))
        }
    }
}

fn same_person(a: &AffRow, c: &Cust) -> bool {
    a.customer_id.as_deref() == Some(c.id.as_str())
        || (a.email.is_some() && a.email == c.email)
        || (a.phone.is_some() && a.phone == c.phone)
}

#[allow(clippy::too_many_arguments)]
async fn insert_commission(
    conn: &mut SqliteConnection,
    site_id: &str,
    conversion_id: &str,
    affiliate_id: &str,
    level: i64,
    amount: i64,
    approve_at: i64,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO commissions (id, site_id, conversion_id, affiliate_id, level, kind, amount, status,
           approve_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'commission', ?, 'pending', ?, ?, ?)",
    )
    .bind(new_id("com"))
    .bind(site_id)
    .bind(conversion_id)
    .bind(affiliate_id)
    .bind(level)
    .bind(amount)
    .bind(approve_at)
    .bind(now)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

/// Normative algorithm: contract section 6 "Conversion recording algorithm". One `db.write` transaction.
pub async fn record(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    input: ConversionInput,
    source: ConversionSource,
) -> Result<ConversionResult> {
    let _ = secrets;
    let site = &ctx.site;
    let now = time::now();
    let order_id = input.order_id.trim().to_string();
    if order_id.is_empty() || order_id.chars().count() > 200 {
        return Err(invalid(
            "order_id",
            "invalid_order_id",
            "order_id must be 1 to 200 characters",
        ));
    }
    if input.amount_paid < 0 {
        return Err(invalid(
            "amount_paid",
            "invalid_amount",
            "amount_paid must be zero or more",
        ));
    }
    if input.subtotal.is_some_and(|s| s < 0) {
        return Err(invalid(
            "subtotal",
            "invalid_amount",
            "subtotal must be zero or more",
        ));
    }
    let occurred_at = match input
        .occurred_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => time::parse_rfc3339(s)?,
        None => now,
    };
    let currency = input
        .currency
        .as_deref()
        .map(|c| c.trim().to_uppercase())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| site.currency.clone());
    let metadata = match &input.metadata {
        Some(m) => {
            let s = m.to_string();
            if s.len() > 10_000 {
                return Err(invalid("metadata", "too_large", "metadata is too large"));
            }
            s
        }
        None => "{}".to_string(),
    };
    // Soft limit: the conversion is always recorded, only flagged.
    let over_limit =
        match limits::check(db, cfg, &ctx.account, LimitKind::ConversionsThisMonth).await {
            Ok(()) => false,
            Err(Error::LimitExceeded { .. }) => true,
            Err(e) => return Err(e),
        };

    let mut tx = db.write.begin().await?;

    // 1. idempotency
    let existing: Option<(String, i64)> = sqlx::query_as(
        "SELECT id, amount_paid FROM conversions WHERE site_id = ? AND order_id = ?",
    )
    .bind(&site.id)
    .bind(&order_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((eid, eamount)) = existing {
        let conversion = load_dto(&mut tx, &site.id, &eid).await?;
        let comms = commissions::for_conversion(&mut *tx, &site.id, &eid).await?;
        let mut warnings = vec![];
        if eamount != input.amount_paid {
            warnings.push("order_id_replayed_with_different_payload".to_string());
        }
        return Ok(ConversionResult {
            conversion,
            created: false,
            commissions: comms,
            share_kit: None,
            share_token: None,
            portal_url: None,
            warnings,
        });
    }
    let mut warnings: Vec<String> = vec![];

    // 2. customer
    let customer = match &input.customer {
        Some(c) => upsert_customer(&mut tx, &site.id, c, now).await?,
        None => None,
    };

    // 3. promo usage
    let code_raw = input
        .code
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ref_raw = input
        .r#ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let resolved = match code_raw {
        Some(c) => tular_promo::codes::resolve(&mut *tx, &site.id, c).await?,
        None => None,
    };
    if code_raw.is_some() && resolved.is_none() {
        warnings.push("code_not_found".to_string());
    }
    let mut quote_id: Option<String> = None;
    let mut promo_amounts: Vec<(String, i64)> = vec![];
    let mut code_id: Option<String> = None;
    let mut cand_aff: Option<String> = None;
    let mut subtotal = input.subtotal.unwrap_or(input.amount_paid);
    let mut discount_total = if input.subtotal.is_some() {
        (subtotal - input.amount_paid).max(0)
    } else {
        0
    };
    if let Some(qid) = input
        .quote_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let q = pricing::commit_quote(&mut tx, &site.id, qid, now).await?;
        quote_id = Some(q.quote_id.clone());
        promo_amounts = q.promo_amounts;
        code_id = q.code_id;
        cand_aff = q.affiliate_id;
        subtotal = q.subtotal;
        discount_total = q.discount_total;
    } else if let Some(r) = &resolved
        && r.code.kind == tular_promo::CodeKind::Promo
    {
        let eval = pricing::evaluate_for_conversion(
            &mut tx,
            ctx,
            code_raw,
            ref_raw,
            input.customer.as_ref(),
            subtotal,
            now,
        )
        .await?;
        promo_amounts = eval.promo_amounts;
        code_id = eval.code_id;
        cand_aff = eval.affiliate_id;
        subtotal = eval.subtotal;
        discount_total = eval.discount_total;
        warnings.extend(eval.warnings);
    }

    // 4. attribution (L1): quote, else affiliate code, else ref
    if cand_aff.is_none()
        && let Some(r) = &resolved
        && r.code.kind == tular_promo::CodeKind::Affiliate
    {
        cand_aff = r.affiliate_id.clone();
        if code_id.is_none() {
            code_id = Some(r.code.id.clone());
        }
    }
    if cand_aff.is_none()
        && let Some(rf) = ref_raw
    {
        match tular_promo::codes::resolve(&mut *tx, &site.id, rf).await? {
            Some(r) if r.code.kind == tular_promo::CodeKind::Affiliate => {
                cand_aff = r.affiliate_id;
            }
            _ => warnings.push("ref_not_found".to_string()),
        }
    }
    let mut l1: Option<AffRow> = None;
    if let Some(aid) = &cand_aff {
        match affiliates::load_row(&mut *tx, &site.id, aid).await {
            Ok(a) => {
                if a.status == AffiliateStatus::Blocked {
                    warnings.push("affiliate_blocked".to_string());
                } else if a.status == AffiliateStatus::Pending {
                    warnings.push("affiliate_pending".to_string());
                } else if customer.as_ref().is_some_and(|c| same_person(&a, c)) {
                    warnings.push("self_referral".to_string());
                } else {
                    l1 = Some(a);
                }
            }
            Err(Error::NotFound) => warnings.push("affiliate_not_found".to_string()),
            Err(e) => return Err(e),
        }
    }

    // 5. over limit
    if over_limit {
        warnings.push("over_limit".to_string());
    }

    // 6. insert conversion
    let product_name = match input
        .product_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => p.to_string(),
        None => {
            let mut name: Option<String> = None;
            if let Some(qid) = &quote_id {
                let rj: Option<String> = sqlx::query_scalar(
                    "SELECT result_json FROM quotes WHERE id = ? AND site_id = ?",
                )
                .bind(qid)
                .bind(&site.id)
                .fetch_optional(&mut *tx)
                .await?;
                name = rj
                    .and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok())
                    .and_then(|v| v["lines"][0]["name"].as_str().map(str::to_string))
                    .filter(|s| !s.is_empty());
            }
            name.unwrap_or_else(|| site.name.clone())
        }
    };
    let conv_id = new_id("cnv");
    sqlx::query(
        "INSERT INTO conversions (id, site_id, order_id, quote_id, customer_id, affiliate_id, code_id,
           product_name, subtotal, discount_total, amount_paid, currency, status, source, over_limit,
           metadata, occurred_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'completed', ?, ?, ?, ?, ?)",
    )
    .bind(&conv_id)
    .bind(&site.id)
    .bind(&order_id)
    .bind(&quote_id)
    .bind(customer.as_ref().map(|c| c.id.clone()))
    .bind(l1.as_ref().map(|a| a.id.clone()))
    .bind(&code_id)
    .bind(&product_name)
    .bind(subtotal)
    .bind(discount_total)
    .bind(input.amount_paid)
    .bind(&currency)
    .bind(source)
    .bind(over_limit)
    .bind(&metadata)
    .bind(occurred_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    for (pid, amount) in &promo_amounts {
        sqlx::query(
            "INSERT OR IGNORE INTO conversion_promos (conversion_id, promo_id, amount) VALUES (?, ?, ?)",
        )
        .bind(&conv_id)
        .bind(pid)
        .bind(amount)
        .execute(&mut *tx)
        .await?;
    }

    // 7. commissions
    let prog = program::load(&mut *tx, &site.id).await?;
    if let (Some(p), Some(a1)) = (prog.as_ref(), l1.as_ref())
        && p.status == ProgramStatus::Active
        && input.amount_paid > 0
    {
        let approve_at = occurred_at + p.hold_days * 86_400;
        let v1 = a1.l1_value_override.unwrap_or(p.l1_value);
        let c1 = util::rate(p.l1_type, v1, input.amount_paid);
        if c1 > 0 {
            insert_commission(&mut tx, &site.id, &conv_id, &a1.id, 1, c1, approve_at, now).await?;
        }
        if p.l2_value > 0
            && let Some(pid) = &a1.parent_id
        {
            match affiliates::load_row(&mut *tx, &site.id, pid).await {
                Ok(parent) => {
                    let parent_is_buyer =
                        customer.as_ref().is_some_and(|c| same_person(&parent, c));
                    if parent.status == AffiliateStatus::Active && !parent_is_buyer {
                        let v2 = parent.l2_value_override.unwrap_or(p.l2_value);
                        let c2 = util::rate(p.l2_type, v2, input.amount_paid);
                        if c2 > 0 {
                            insert_commission(
                                &mut tx, &site.id, &conv_id, &parent.id, 2, c2, approve_at, now,
                            )
                            .await?;
                        }
                    }
                }
                Err(Error::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
    }

    // 8. auto-enroll the buyer
    let mut buyer: Option<AffRow> = None;
    let mut portal_url: Option<String> = None;
    let mut enrolled_now = false;
    if let (Some(p), Some(c)) = (prog.as_ref(), customer.as_ref())
        && p.status == ProgramStatus::Active
        && p.auto_enroll_buyers
        && (c.email.is_some() || c.phone.is_some())
    {
        match affiliates::find_for_buyer(
            &mut tx,
            &site.id,
            Some(&c.id),
            c.email.as_deref(),
            c.phone.as_deref(),
        )
        .await?
        {
            Some(existing) => {
                if existing.status != AffiliateStatus::Blocked {
                    buyer = Some(existing);
                }
            }
            None => {
                let name = if !c.name.is_empty() {
                    c.name.clone()
                } else if let Some(e) = &c.email {
                    e.split('@').next().unwrap_or("").to_string()
                } else {
                    String::new()
                };
                let name = if name.trim().is_empty() {
                    "Pembeli".to_string()
                } else {
                    name
                };
                let made = affiliates::insert_affiliate(
                    &mut tx,
                    &site.id,
                    NewAff {
                        name,
                        email: c.email.clone(),
                        phone: c.phone.clone(),
                        parent_id: l1.as_ref().map(|a| a.id.clone()),
                        status: AffiliateStatus::Active,
                        source: AffiliateSource::Buyer,
                        customer_id: Some(c.id.clone()),
                        custom_code: None,
                    },
                )
                .await?;
                portal_url = Some(affiliates::portal_url(cfg, &made.portal_raw));
                enrolled_now = true;
                buyer = Some(made.row);
            }
        }
    }

    // 9. jobs and webhooks
    let conversion = load_dto(&mut tx, &site.id, &conv_id).await?;
    let comms = commissions::for_conversion(&mut *tx, &site.id, &conv_id).await?;
    if let (Some(b), Some(c)) = (buyer.as_ref(), customer.as_ref()) {
        let mut vars = affiliates::affiliate_vars(cfg, site, b, prog.as_ref());
        if let Some(pu) = &portal_url {
            vars.insert("portal".into(), pu.clone());
        }
        vars.insert("produk".into(), product_name.clone());
        if let Some(email) = &c.email {
            let ty = load_template(&mut *tx, &site.id, TemplateKind::ThankYouEmail).await?;
            if ty.enabled {
                jobs::enqueue(
                    &mut tx,
                    "send_email",
                    Some(&site.id),
                    serde_json::json!({
                        "to": email,
                        "kind": "thank_you_email",
                        "site_id": site.id,
                        "vars": vars,
                    }),
                    now + ty.delay_hours * 3600,
                )
                .await?;
            }
        }
        let rem = load_template(&mut *tx, &site.id, TemplateKind::ReminderEmail).await?;
        if rem.enabled {
            jobs::enqueue(
                &mut tx,
                "reminder",
                Some(&site.id),
                serde_json::json!({ "conversion_id": conv_id, "site_id": site.id }),
                occurred_at + rem.delay_hours * 3600,
            )
            .await?;
        }
    }
    webhooks::emit(
        &mut tx,
        &site.id,
        "conversion.created",
        serde_json::json!({
            "conversion": conversion,
            "commissions": comms,
            "warnings": warnings,
        }),
    )
    .await?;
    if enrolled_now && let Some(b) = &buyer {
        let d = affiliates::dto(b.clone(), site, prog.as_ref(), Some(&cfg.base_url), None);
        webhooks::emit(
            &mut tx,
            &site.id,
            "affiliate.created",
            serde_json::json!({ "affiliate": d }),
        )
        .await?;
    }

    // 10. audit
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&site.id),
        &ctx.actor,
        "conversion.record",
        Some(&conv_id),
        serde_json::json!({ "order_id": order_id, "amount_paid": input.amount_paid, "source": source }),
    )
    .await?;
    tx.commit().await?;

    let (share_kit, share_token) = match &buyer {
        Some(b) => (
            Some(affiliates::build_share_kit(db, cfg, site, &ctx.account, b, prog.as_ref()).await?),
            Some(b.share_token.clone()),
        ),
        None => (None, None),
    };
    Ok(ConversionResult {
        conversion,
        created: true,
        commissions: comms,
        share_kit,
        share_token,
        portal_url,
        warnings,
    })
}

pub async fn refund(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Conversion> {
    let now = time::now();
    let site_id = &ctx.site.id;
    let mut tx = db.write.begin().await?;
    let (status, code_id): (ConversionStatus, Option<String>) =
        sqlx::query_as("SELECT status, code_id FROM conversions WHERE id = ? AND site_id = ?")
            .bind(id)
            .bind(site_id)
            .fetch_one(&mut *tx)
            .await?;
    if status == ConversionStatus::Refunded {
        return Err(Error::Conflict("conversion is already refunded".into()));
    }
    sqlx::query(
        "UPDATE conversions SET status = 'refunded', refunded_at = ? WHERE id = ? AND site_id = ?",
    )
    .bind(now)
    .bind(id)
    .bind(site_id)
    .execute(&mut *tx)
    .await?;
    type CRow = (String, String, i64, i64, CommissionStatus, Option<String>);
    let comms: Vec<CRow> = sqlx::query_as(
        "SELECT id, affiliate_id, level, amount, status, payout_id FROM commissions
         WHERE conversion_id = ? AND site_id = ? AND kind = 'commission'",
    )
    .bind(id)
    .bind(site_id)
    .fetch_all(&mut *tx)
    .await?;
    for (cid, aff, level, amount, st, payout_id) in comms {
        match st {
            CommissionStatus::Pending | CommissionStatus::Approved => {
                sqlx::query(
                    "UPDATE commissions SET status = 'reversed', payout_id = NULL, updated_at = ? WHERE id = ?",
                )
                .bind(now)
                .bind(&cid)
                .execute(&mut *tx)
                .await?;
                if let Some(pid) = payout_id {
                    // The commission was part of a pending payout request: shrink or cancel it.
                    let cur: Option<(i64, PayoutStatus)> = sqlx::query_as(
                        "SELECT amount, status FROM payouts WHERE id = ? AND site_id = ?",
                    )
                    .bind(&pid)
                    .bind(site_id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if let Some((pamount, PayoutStatus::Requested)) = cur {
                        let left = pamount - amount;
                        if left > 0 {
                            sqlx::query("UPDATE payouts SET amount = ? WHERE id = ?")
                                .bind(left)
                                .bind(&pid)
                                .execute(&mut *tx)
                                .await?;
                        } else {
                            sqlx::query(
                                "UPDATE payouts SET status = 'rejected', decided_at = ?, note = 'cancelled: commissions reversed' WHERE id = ?",
                            )
                            .bind(now)
                            .bind(&pid)
                            .execute(&mut *tx)
                            .await?;
                            sqlx::query(
                                "UPDATE commissions SET payout_id = NULL, updated_at = ? WHERE payout_id = ?",
                            )
                            .bind(now)
                            .bind(&pid)
                            .execute(&mut *tx)
                            .await?;
                        }
                    }
                }
            }
            CommissionStatus::Paid => {
                sqlx::query(
                    "INSERT INTO commissions (id, site_id, conversion_id, affiliate_id, level, kind, amount,
                       status, approve_at, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, 'adjustment', ?, 'approved', ?, ?, ?)",
                )
                .bind(new_id("com"))
                .bind(site_id)
                .bind(id)
                .bind(&aff)
                .bind(level)
                .bind(-amount)
                .bind(now)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
            CommissionStatus::Reversed => {}
        }
    }
    let has_promos: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM conversion_promos WHERE conversion_id = ?)
             OR EXISTS(SELECT 1 FROM codes WHERE id = ? AND kind = 'promo')",
    )
    .bind(id)
    .bind(&code_id)
    .fetch_one(&mut *tx)
    .await?;
    if has_promos {
        pricing::refund_release(&mut tx, site_id, id).await?;
    }
    let conv = load_dto(&mut tx, site_id, id).await?;
    webhooks::emit(
        &mut tx,
        site_id,
        "conversion.refunded",
        serde_json::json!({ "conversion": conv }),
    )
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(site_id),
        &ctx.actor,
        "conversion.refund",
        Some(id),
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(conv)
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<ConversionStatus>,
    affiliate_id: Option<&str>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Conversion>> {
    let limit = limit.clamp(1, 200);
    let cur = decode_cursor(cursor);
    let mut sql = format!("{CONV_SELECT} WHERE v.site_id = ?");
    if status.is_some() {
        sql.push_str(" AND v.status = ?");
    }
    if affiliate_id.is_some() {
        sql.push_str(" AND v.affiliate_id = ?");
    }
    if cur.is_some() {
        sql.push_str(" AND (v.occurred_at < ? OR (v.occurred_at = ? AND v.id < ?))");
    }
    sql.push_str(" ORDER BY v.occurred_at DESC, v.id DESC LIMIT ?");
    let mut q = sqlx::query_as::<_, ConvRow>(sqlx::AssertSqlSafe(sql)).bind(&ctx.site.id);
    if let Some(s) = status {
        q = q.bind(s);
    }
    if let Some(a) = affiliate_id {
        q = q.bind(a.to_string());
    }
    if let Some((ts, id)) = &cur {
        q = q.bind(*ts).bind(*ts).bind(id.clone());
    }
    let mut rows = q.bind(limit + 1).fetch_all(&db.read).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last().map(|r| encode_cursor(r.occurred_at, &r.id))
    } else {
        None
    };
    Ok(Page::new(
        rows.into_iter().map(Conversion::from).collect(),
        next,
    ))
}

pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Conversion> {
    let mut conn = db.read.acquire().await?;
    load_dto(&mut conn, &ctx.site.id, id).await
}
