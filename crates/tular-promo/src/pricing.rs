//! Pricing: quote (preview / reserve), commit, conversion evaluation, expiry, refund release.
//! The algorithm follows contract section 5 step by step.
use crate::{codes, promos, types::*};
use sqlx::{Row, SqliteConnection};
use tular_core::{
    Config, Db, Error, KeyKind, Result, SiteCtx, crypto::sha256_hex, ids::new_id, invalid, money,
    phone, time,
};

const REFERRAL_NAME: &str = "Diskon dari teman";

// ---------------------------------------------------------------------------
// internal model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Spec {
    Percent { bp: i64, max: Option<i64> },
    Fixed(i64),
    FixedPrice(i64),
}

#[derive(Debug, Clone)]
struct Cand {
    source: DiscountSource,
    promo: Option<PromoRow>,
    /// Code text shown on the discount (promo code or affiliate code).
    code: Option<String>,
    name: String,
    stackable: bool,
    from_code: bool,
    eligible: Vec<usize>,
    spec: Spec,
}

struct Computed {
    lines: Vec<QuoteLine>,
    subtotal: i64,
    chosen: Vec<(Cand, i64)>,
    rejected: Vec<RejectedCode>,
    affiliate_id: Option<String>,
    affiliate_code: Option<String>,
    code_id: Option<String>,
    customer_key: Option<String>,
    /// Promos with slots that were looked at: (row, active holds excluding the own quote).
    slot_info: Vec<(PromoRow, i64)>,
}

impl Computed {
    fn discount_total(&self) -> i64 {
        self.chosen.iter().map(|(_, a)| *a).sum()
    }
}

fn apply_one(spec: &Spec, eligible: &[usize], lines: &[QuoteLine], rem: &mut [i64]) -> i64 {
    let running: i64 = eligible.iter().map(|&i| rem[i]).sum();
    if running <= 0 {
        return 0;
    }
    let amount = match spec {
        Spec::FixedPrice(price) => {
            // per line, limited to what is left of that line
            let mut total = 0;
            for &i in eligible {
                let d = ((lines[i].unit_price - price).max(0))
                    .saturating_mul(lines[i].qty)
                    .min(rem[i]);
                rem[i] -= d;
                total += d;
            }
            return total;
        }
        Spec::Percent { bp, max } => money::bp(running, *bp).min(max.unwrap_or(i64::MAX)),
        Spec::Fixed(v) => *v,
    }
    .clamp(0, running);
    // distribute proportionally, remainder to the last lines
    let mut shares: Vec<i64> = eligible
        .iter()
        .map(|&i| ((amount as i128 * rem[i] as i128) / running as i128) as i64)
        .collect();
    let mut left = amount - shares.iter().sum::<i64>();
    for (k, &i) in eligible.iter().enumerate().rev() {
        if left == 0 {
            break;
        }
        let room = rem[i] - shares[k];
        let add = left.min(room.max(0));
        shares[k] += add;
        left -= add;
    }
    for (k, &i) in eligible.iter().enumerate() {
        rem[i] -= shares[k];
    }
    amount - left
}

/// Sequential amounts of `set` (indices into `cands`) in order.
fn amounts_for(lines: &[QuoteLine], cands: &[Cand], set: &[usize]) -> Vec<i64> {
    let mut rem: Vec<i64> = lines.iter().map(|l| l.line_total).collect();
    set.iter()
        .map(|&c| apply_one(&cands[c].spec, &cands[c].eligible, lines, &mut rem))
        .collect()
}

/// Stacking (step 6). Returns chosen `(cand index, amount)` in candidate order.
fn choose(lines: &[QuoteLine], cands: &[Cand], applicable: &[usize]) -> Vec<(usize, i64)> {
    let mut sets: Vec<Vec<usize>> = Vec::new();
    if applicable.iter().all(|&i| cands[i].stackable) {
        sets.push(applicable.to_vec());
    } else {
        sets.push(
            applicable
                .iter()
                .copied()
                .filter(|&i| cands[i].stackable)
                .collect(),
        );
        for &i in applicable.iter().filter(|&&i| !cands[i].stackable) {
            sets.push(vec![i]);
        }
    }
    let mut best: Option<(i64, Vec<(usize, i64)>)> = None;
    for set in sets {
        let amounts = amounts_for(lines, cands, &set);
        let sum: i64 = amounts.iter().sum();
        // lowest total == highest discount; strict '>' keeps the earlier set on ties
        if best.as_ref().is_none_or(|(b, _)| sum > *b) {
            best = Some((sum, set.into_iter().zip(amounts).collect()));
        }
    }
    best.map(|(_, v)| v)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, a)| *a > 0)
        .collect()
}

// ---------------------------------------------------------------------------
// compute
// ---------------------------------------------------------------------------

fn build_lines(
    items: &[QuoteItem],
    subtotal: Option<i64>,
    products: &[(String, String, i64)],
) -> Result<Vec<QuoteLine>> {
    if items.is_empty() {
        let s = subtotal.ok_or_else(|| {
            invalid(
                "subtotal",
                "subtotal_required",
                "items or subtotal is required",
            )
        })?;
        if s < 0 {
            return Err(invalid(
                "subtotal",
                "invalid_value",
                "subtotal must be >= 0",
            ));
        }
        return Ok(vec![QuoteLine {
            sku: None,
            name: "Order".into(),
            unit_price: s,
            qty: 1,
            line_total: s,
        }]);
    }
    let mut lines = Vec::with_capacity(items.len());
    for it in items {
        let qty = it.qty.unwrap_or(1);
        if !(1..=1000).contains(&qty) {
            return Err(invalid("items", "invalid_qty", "qty must be 1..=1000"));
        }
        let sku = it
            .sku
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let product = sku
            .as_ref()
            .and_then(|s| products.iter().find(|(psku, _, _)| psku == s));
        let (name, unit) = match product {
            Some((_, pname, price)) => (pname.clone(), *price),
            None => {
                let unit = it.unit_price.ok_or_else(|| {
                    invalid(
                        "items",
                        "unit_price_required",
                        "unit_price is required for unknown items",
                    )
                })?;
                if unit < 0 {
                    return Err(invalid("items", "invalid_value", "unit_price must be >= 0"));
                }
                (
                    it.name
                        .clone()
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or_else(|| "Item".to_string()),
                    unit,
                )
            }
        };
        lines.push(QuoteLine {
            sku,
            name,
            unit_price: unit,
            qty,
            line_total: unit
                .checked_mul(qty)
                .ok_or_else(|| invalid("items", "invalid_value", "line total overflows"))?,
        });
    }
    Ok(lines)
}

struct CustomerLookup {
    id: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    key: Option<String>,
}

async fn lookup_customer(
    conn: &mut SqliteConnection,
    site_id: &str,
    c: Option<&CustomerInput>,
) -> Result<CustomerLookup> {
    let email = c
        .and_then(|c| c.email.as_deref())
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty());
    let phone = c
        .and_then(|c| c.phone.as_deref())
        .and_then(phone::normalize);
    let key = email
        .as_deref()
        .map(sha256_hex)
        .or_else(|| phone.as_deref().map(sha256_hex));
    let mut id: Option<String> = None;
    if let Some(e) = &email {
        id = sqlx::query_scalar("SELECT id FROM customers WHERE site_id = ? AND email = ?")
            .bind(site_id)
            .bind(e)
            .fetch_optional(&mut *conn)
            .await?;
    }
    if id.is_none()
        && let Some(p) = &phone
    {
        id = sqlx::query_scalar("SELECT id FROM customers WHERE site_id = ? AND phone = ?")
            .bind(site_id)
            .bind(p)
            .fetch_optional(&mut *conn)
            .await?;
    }
    Ok(CustomerLookup {
        id,
        email,
        phone,
        key,
    })
}

fn spec_of(p: &PromoRow) -> Spec {
    match p.discount_type {
        DiscountType::Percent => Spec::Percent {
            bp: p.value,
            max: p.max_discount,
        },
        DiscountType::Fixed => Spec::Fixed(p.value),
        DiscountType::FixedPrice => Spec::FixedPrice(p.value),
    }
}

/// Eligibility of one promo (step 4). `Ok(Err(reason))` = rejected.
#[allow(clippy::too_many_arguments)]
async fn eligibility(
    conn: &mut SqliteConnection,
    site_id: &str,
    p: &PromoRow,
    lines: &[QuoteLine],
    now: i64,
    own_ref: Option<&str>,
    customer_id: Option<&str>,
    slot_info: &mut Vec<(PromoRow, i64)>,
) -> Result<std::result::Result<Vec<usize>, RejectReason>> {
    let mut held = 0;
    if p.slots_total.is_some() {
        held = promos::active_holds(conn, site_id, &p.id, now, own_ref).await?;
        if !slot_info.iter().any(|(r, _)| r.id == p.id) {
            slot_info.push((p.clone(), held));
        }
    }
    if p.status != PromoStatus::Active {
        return Ok(Err(RejectReason::Inactive));
    }
    if matches!(p.starts_at, Some(s) if now < s) {
        return Ok(Err(RejectReason::NotStarted));
    }
    if matches!(p.ends_at, Some(e) if now >= e) {
        return Ok(Err(RejectReason::Expired));
    }
    let eligible: Vec<usize> = if p.product_skus.is_empty() {
        (0..lines.len()).collect()
    } else {
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.sku.as_ref().is_some_and(|s| p.product_skus.contains(s)))
            .map(|(i, _)| i)
            .collect()
    };
    if !p.product_skus.is_empty() && eligible.is_empty() {
        return Ok(Err(RejectReason::ScopeMismatch));
    }
    let base: i64 = eligible.iter().map(|&i| lines[i].line_total).sum();
    if base < p.min_subtotal {
        return Ok(Err(RejectReason::MinSubtotal));
    }
    if let Some(total) = p.slots_total
        && total - p.slots_used - held <= 0
    {
        return Ok(Err(RejectReason::SlotsFull));
    }
    if let (Some(limit), Some(cid)) = (p.per_customer_limit, customer_id) {
        let used: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM conversions c JOIN conversion_promos cp ON cp.conversion_id = c.id
             WHERE c.site_id = ? AND c.customer_id = ? AND cp.promo_id = ? AND c.status = 'completed'",
        )
        .bind(site_id)
        .bind(cid)
        .bind(&p.id)
        .fetch_one(&mut *conn)
        .await?;
        if used >= limit {
            return Ok(Err(RejectReason::PerCustomerLimit));
        }
    }
    Ok(Ok(eligible))
}

async fn compute(
    conn: &mut SqliteConnection,
    ctx: &SiteCtx,
    input: &QuoteInput,
    now: i64,
    include_auto: bool,
    own_ref: Option<&str>,
) -> Result<Computed> {
    let site_id = ctx.site.id.as_str();

    // 1. lines
    let items = input.items.clone().unwrap_or_default();
    let mut products: Vec<(String, String, i64)> = Vec::new();
    for it in &items {
        if let Some(sku) = it.sku.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && let Some(row) = sqlx::query(
                "SELECT name, price FROM products WHERE site_id = ? AND sku = ? AND active = 1",
            )
            .bind(site_id)
            .bind(sku)
            .fetch_optional(&mut *conn)
            .await?
        {
            products.push((sku.to_string(), row.try_get("name")?, row.try_get("price")?));
        }
    }
    let lines = build_lines(&items, input.subtotal, &products)?;
    let subtotal: i64 = lines.iter().map(|l| l.line_total).sum();

    // 2. customer
    let cust = lookup_customer(conn, site_id, input.customer.as_ref()).await?;

    let mut cands: Vec<Cand> = Vec::new();
    let mut rejected: Vec<RejectedCode> = Vec::new();
    let mut slot_info: Vec<(PromoRow, i64)> = Vec::new();

    // 3a. auto promos
    if include_auto {
        let autos = sqlx::query_as::<_, PromoRow>(
            "SELECT * FROM promos WHERE site_id = ? AND kind = 'auto' AND status = 'active'
             ORDER BY priority ASC, created_at ASC, id ASC",
        )
        .bind(site_id)
        .fetch_all(&mut *conn)
        .await?;
        for p in autos {
            // auto promos that fail are skipped silently
            if let Ok(eligible) = eligibility(
                conn,
                site_id,
                &p,
                &lines,
                now,
                own_ref,
                cust.id.as_deref(),
                &mut slot_info,
            )
            .await?
            {
                cands.push(Cand {
                    source: DiscountSource::Auto,
                    name: p.name.clone(),
                    stackable: p.stackable,
                    spec: spec_of(&p),
                    promo: Some(p),
                    code: None,
                    from_code: false,
                    eligible,
                });
            }
        }
    }

    // 3b. the code
    let mut aff_from_code: Option<(String, String, String)> = None; // (affiliate_id, code text, code row id)
    let mut promo_code_id: Option<String> = None;
    let raw_code = input
        .code
        .as_deref()
        .map(|c| c.trim().to_uppercase())
        .filter(|c| !c.is_empty());
    if let Some(code) = &raw_code {
        let reject = |rejected: &mut Vec<RejectedCode>, reason| {
            rejected.push(RejectedCode {
                code: code.clone(),
                reason,
            })
        };
        match codes::resolve(&mut *conn, site_id, code).await? {
            None => reject(&mut rejected, RejectReason::NotFound),
            Some(r) => match r.code.kind {
                CodeKind::Affiliate => match r.affiliate_id {
                    Some(aid) if r.code.status == CodeStatus::Active => {
                        aff_from_code = Some((aid, code.clone(), r.code.id.clone()));
                    }
                    _ => reject(&mut rejected, RejectReason::Inactive),
                },
                CodeKind::Promo => match r.promo {
                    Some(p) if p.kind == PromoKind::Code => {
                        if r.code.status != CodeStatus::Active {
                            reject(&mut rejected, RejectReason::Inactive);
                        } else if matches!(r.code.max_uses, Some(m) if r.code.uses >= m) {
                            reject(&mut rejected, RejectReason::MaxUses);
                        } else {
                            match eligibility(
                                conn,
                                site_id,
                                &p,
                                &lines,
                                now,
                                own_ref,
                                cust.id.as_deref(),
                                &mut slot_info,
                            )
                            .await?
                            {
                                Err(reason) => reject(&mut rejected, reason),
                                Ok(eligible) => {
                                    promo_code_id = Some(r.code.id.clone());
                                    cands.push(Cand {
                                        source: DiscountSource::Code,
                                        name: p.name.clone(),
                                        stackable: p.stackable,
                                        spec: spec_of(&p),
                                        promo: Some(p),
                                        code: Some(code.clone()),
                                        from_code: true,
                                        eligible,
                                    });
                                }
                            }
                        }
                    }
                    _ => reject(&mut rejected, RejectReason::NotFound),
                },
            },
        }
    }

    // 3c. referral
    let mut affiliate_id = None;
    let mut affiliate_code = None;
    let mut aff_code_id = None;
    // (affiliate_id, code text, code row id, came from the `code` field)
    let referral_input: Option<(String, String, String, bool)> =
        if let Some((a, c, cid)) = aff_from_code {
            Some((a, c, cid, true))
        } else if let Some(r) = input
            .r#ref
            .as_deref()
            .map(|r| r.trim().to_uppercase())
            .filter(|r| !r.is_empty())
        {
            match codes::resolve(&mut *conn, site_id, &r).await? {
                Some(rc)
                    if rc.code.kind == CodeKind::Affiliate
                        && rc.code.status == CodeStatus::Active
                        && rc.affiliate_id.is_some() =>
                {
                    rc.affiliate_id.map(|a| (a, r, rc.code.id, false))
                }
                _ => None,
            }
        } else {
            None
        };
    if let Some((aid, code_text, code_row_id, via_code)) = referral_input {
        let program = sqlx::query(
            "SELECT status, buyer_discount_type, buyer_discount_value, buyer_discount_max,
                    buyer_discount_stackable FROM programs WHERE site_id = ?",
        )
        .bind(site_id)
        .fetch_optional(&mut *conn)
        .await?;
        let aff = sqlx::query(
            "SELECT status, email, phone, customer_id FROM affiliates WHERE id = ? AND site_id = ?",
        )
        .bind(&aid)
        .bind(site_id)
        .fetch_optional(&mut *conn)
        .await?;
        let mut reject = |reason| {
            if via_code {
                rejected.push(RejectedCode {
                    code: code_text.clone(),
                    reason,
                });
            }
        };
        match (program, aff) {
            (Some(prog), Some(aff)) => {
                let prog_status: String = prog.try_get("status")?;
                let aff_status: String = aff.try_get("status")?;
                if prog_status != "active" {
                    reject(RejectReason::ProgramInactive);
                } else if aff_status != "active" {
                    reject(RejectReason::Inactive);
                } else {
                    let a_email: Option<String> = aff.try_get("email")?;
                    let a_phone: Option<String> = aff.try_get("phone")?;
                    let a_cust: Option<String> = aff.try_get("customer_id")?;
                    let same_email = matches!((&a_email, &cust.email),
                        (Some(a), Some(c)) if a.eq_ignore_ascii_case(c));
                    let same_phone = matches!((a_phone.as_deref().and_then(phone::normalize), &cust.phone),
                        (Some(a), Some(c)) if a == *c);
                    let same_cust = matches!((&a_cust, &cust.id), (Some(a), Some(c)) if a == c);
                    if same_email || same_phone || same_cust {
                        // self-referral is always reported, no attribution
                        rejected.push(RejectedCode {
                            code: code_text.clone(),
                            reason: RejectReason::SelfReferral,
                        });
                    } else {
                        affiliate_id = Some(aid);
                        affiliate_code = Some(code_text.clone());
                        aff_code_id = Some(code_row_id);
                        let value: i64 = prog.try_get("buyer_discount_value")?;
                        if value > 0 {
                            let ty: String = prog.try_get("buyer_discount_type")?;
                            let max: Option<i64> = prog.try_get("buyer_discount_max")?;
                            let stackable: bool = prog.try_get("buyer_discount_stackable")?;
                            cands.push(Cand {
                                source: DiscountSource::Referral,
                                promo: None,
                                code: Some(code_text.clone()),
                                name: REFERRAL_NAME.to_string(),
                                stackable,
                                from_code: via_code,
                                eligible: (0..lines.len()).collect(),
                                spec: if ty == "fixed" {
                                    Spec::Fixed(value)
                                } else {
                                    Spec::Percent { bp: value, max }
                                },
                            });
                        }
                    }
                }
            }
            (None, _) => reject(RejectReason::ProgramInactive),
            (_, None) => reject(RejectReason::Inactive),
        }
    }

    // 5 + 6. amounts and stacking
    let applicable: Vec<usize> = (0..cands.len()).collect();
    let picked = choose(&lines, &cands, &applicable);
    for (i, c) in cands.iter().enumerate() {
        // only code candidates that were applicable but lost the stacking round
        if c.from_code
            && !picked.iter().any(|(p, _)| *p == i)
            && amounts_for(&lines, &cands, &[i])
                .first()
                .copied()
                .unwrap_or(0)
                > 0
        {
            rejected.push(RejectedCode {
                code: c.code.clone().unwrap_or_default(),
                reason: RejectReason::NotStackable,
            });
        }
    }
    let chosen: Vec<(Cand, i64)> = picked
        .into_iter()
        .map(|(i, a)| (cands[i].clone(), a))
        .collect();

    // the promo code row is only remembered when its promo had an effect
    let promo_code_effective =
        promo_code_id.filter(|_| chosen.iter().any(|(c, _)| c.source == DiscountSource::Code));
    let code_id = promo_code_effective.or(aff_code_id.filter(|_| raw_code.is_some()));

    Ok(Computed {
        lines,
        subtotal,
        chosen,
        rejected,
        affiliate_id,
        affiliate_code,
        code_id,
        customer_key: cust.key,
        slot_info,
    })
}

fn finish(ctx: &SiteCtx, c: &Computed, quote: Option<(String, i64)>) -> QuoteResult {
    let discount_total = c.discount_total();
    let total = (c.subtotal - discount_total).max(0);
    let reserved = quote.is_some();
    let slots = c
        .slot_info
        .iter()
        .map(|(row, held)| {
            let mine = reserved
                && c.chosen
                    .iter()
                    .any(|(cand, _)| cand.promo.as_ref().is_some_and(|p| p.id == row.id));
            promos::slots_from(row, held + i64::from(mine))
        })
        .collect();
    QuoteResult {
        expires_at: quote.as_ref().map(|(_, e)| time::to_rfc3339(*e)),
        quote_id: quote.map(|(id, _)| id),
        currency: ctx.site.currency.clone(),
        lines: c.lines.clone(),
        subtotal: c.subtotal,
        discounts: c
            .chosen
            .iter()
            .map(|(cand, amount)| AppliedDiscount {
                source: cand.source,
                promo_id: cand.promo.as_ref().map(|p| p.id.clone()),
                code: cand.code.clone(),
                name: cand.name.clone(),
                amount: *amount,
            })
            .collect(),
        discount_total,
        total,
        affiliate_code: c.affiliate_code.clone(),
        rejected: c.rejected.clone(),
        slots,
        formatted_total: money::fmt(
            total,
            &ctx.site.currency,
            ctx.site.currency_exponent.clamp(0, 9) as u32,
        ),
    }
}

// ---------------------------------------------------------------------------
// public API
// ---------------------------------------------------------------------------

pub async fn quote(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    input: QuoteInput,
    mode: QuoteMode,
) -> Result<QuoteResult> {
    quote_at(db, cfg, ctx, input, mode, time::now()).await
}

/// Same as [`quote`] with an injected clock (tests, worker).
pub async fn quote_at(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    input: QuoteInput,
    mode: QuoteMode,
    now: i64,
) -> Result<QuoteResult> {
    if let Some(r) = &input.checkout_ref
        && r.len() > 200
    {
        return Err(invalid(
            "checkout_ref",
            "invalid_value",
            "checkout_ref is too long",
        ));
    }
    match mode {
        QuoteMode::Preview => {
            let mut conn = db.read.acquire().await?;
            let c = compute(&mut conn, ctx, &input, now, true, None).await?;
            Ok(finish(ctx, &c, None))
        }
        QuoteMode::Reserve => {
            if ctx.key_kind == Some(KeyKind::Pk) {
                return Err(Error::Forbidden);
            }
            let checkout_ref = input
                .checkout_ref
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(str::to_string);
            let hold = cfg.hold_minutes.max(1) * 60;
            let mut tx = db.write.begin().await?;
            let existing: Option<(String, String)> = match &checkout_ref {
                Some(r) => {
                    sqlx::query_as(
                        "SELECT id, status FROM quotes WHERE site_id = ? AND checkout_ref = ?",
                    )
                    .bind(&ctx.site.id)
                    .bind(r)
                    .fetch_optional(&mut *tx)
                    .await?
                }
                None => None,
            };
            if let Some((_, status)) = &existing
                && status == "committed"
            {
                return Err(Error::Conflict(
                    "checkout_ref is already committed".to_string(),
                ));
            }
            let c = compute(&mut tx, ctx, &input, now, true, checkout_ref.as_deref()).await?;
            let quote_id = existing
                .as_ref()
                .map(|(id, _)| id.clone())
                .unwrap_or_else(|| new_id("quo"));
            let expires = now + hold;
            let result = finish(ctx, &c, Some((quote_id.clone(), expires)));
            let input_json = serde_json::to_string(&input)?;
            let result_json = serde_json::to_string(&result)?;
            if existing.is_some() {
                sqlx::query("DELETE FROM quote_promos WHERE quote_id = ?")
                    .bind(&quote_id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(
                    "UPDATE quotes SET customer_key=?, affiliate_id=?, code_id=?, input_json=?,
                       result_json=?, subtotal=?, total=?, status='held', expires_at=?, created_at=?
                     WHERE id = ? AND site_id = ?",
                )
                .bind(&c.customer_key)
                .bind(&c.affiliate_id)
                .bind(&c.code_id)
                .bind(&input_json)
                .bind(&result_json)
                .bind(result.subtotal)
                .bind(result.total)
                .bind(expires)
                .bind(now)
                .bind(&quote_id)
                .bind(&ctx.site.id)
                .execute(&mut *tx)
                .await?;
            } else {
                sqlx::query(
                    "INSERT INTO quotes (id, site_id, checkout_ref, customer_key, affiliate_id, code_id,
                       input_json, result_json, subtotal, total, status, expires_at, created_at)
                     VALUES (?,?,?,?,?,?,?,?,?,?,'held',?,?)",
                )
                .bind(&quote_id)
                .bind(&ctx.site.id)
                .bind(&checkout_ref)
                .bind(&c.customer_key)
                .bind(&c.affiliate_id)
                .bind(&c.code_id)
                .bind(&input_json)
                .bind(&result_json)
                .bind(result.subtotal)
                .bind(result.total)
                .bind(expires)
                .bind(now)
                .execute(&mut *tx)
                .await?;
            }
            for (cand, amount) in &c.chosen {
                if let Some(p) = &cand.promo {
                    sqlx::query(
                        "INSERT INTO quote_promos (quote_id, promo_id, amount) VALUES (?, ?, ?)",
                    )
                    .bind(&quote_id)
                    .bind(&p.id)
                    .bind(amount)
                    .execute(&mut *tx)
                    .await?;
                }
            }
            tx.commit().await?;
            Ok(result)
        }
    }
}

/// Marks a held (or expired) quote committed and consumes its slots and code uses.
pub async fn commit_quote(
    conn: &mut SqliteConnection,
    site_id: &str,
    quote_id: &str,
    _now: i64,
) -> Result<CommittedQuote> {
    let q = sqlx::query(
        "SELECT status, affiliate_id, code_id, subtotal, total FROM quotes WHERE id = ? AND site_id = ?",
    )
    .bind(quote_id)
    .bind(site_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(Error::NotFound)?;
    let status: String = q.try_get("status")?;
    match status.as_str() {
        "held" | "expired" => {}
        "committed" => return Err(Error::Conflict("quote is already committed".into())),
        _ => return Err(Error::Conflict("quote was released".into())),
    }
    let code_id: Option<String> = q.try_get("code_id")?;
    let subtotal: i64 = q.try_get("subtotal")?;
    let total: i64 = q.try_get("total")?;
    let promo_amounts: Vec<(String, i64)> = sqlx::query_as(
        "SELECT promo_id, amount FROM quote_promos WHERE quote_id = ? ORDER BY rowid",
    )
    .bind(quote_id)
    .fetch_all(&mut *conn)
    .await?;
    for (pid, _) in &promo_amounts {
        sqlx::query("UPDATE promos SET slots_used = slots_used + 1 WHERE id = ? AND site_id = ?")
            .bind(pid)
            .bind(site_id)
            .execute(&mut *conn)
            .await?;
    }
    if let Some(cid) = &code_id {
        sqlx::query(
            "UPDATE codes SET uses = uses + 1 WHERE id = ? AND site_id = ? AND kind = 'promo'",
        )
        .bind(cid)
        .bind(site_id)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query("UPDATE quotes SET status = 'committed' WHERE id = ? AND site_id = ?")
        .bind(quote_id)
        .bind(site_id)
        .execute(&mut *conn)
        .await?;
    Ok(CommittedQuote {
        quote_id: quote_id.to_string(),
        promo_amounts,
        code_id,
        affiliate_id: q.try_get("affiliate_id")?,
        subtotal,
        discount_total: (subtotal - total).max(0),
        total,
    })
}

fn warning_for(r: &RejectedCode) -> String {
    match r.reason {
        RejectReason::SlotsFull => "promo_slots_full".to_string(),
        RejectReason::SelfReferral => "self_referral".to_string(),
        reason => {
            let name = serde_json::to_value(reason)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "invalid".to_string());
            format!("code_{name}")
        }
    }
}

/// Manual/API conversions without a quote: validates the given code and consumes slots/uses
/// directly. Auto promos are not evaluated here (there is no proof they applied).
pub async fn evaluate_for_conversion(
    conn: &mut SqliteConnection,
    ctx: &SiteCtx,
    code: Option<&str>,
    r#ref: Option<&str>,
    customer: Option<&CustomerInput>,
    subtotal: i64,
    now: i64,
) -> Result<ConversionEval> {
    let input = QuoteInput {
        subtotal: Some(subtotal.max(0)),
        code: code.map(str::to_string),
        r#ref: r#ref.map(str::to_string),
        customer: customer.cloned(),
        ..Default::default()
    };
    let c = compute(conn, ctx, &input, now, false, None).await?;
    let mut promo_amounts = Vec::new();
    for (cand, amount) in &c.chosen {
        if let Some(p) = &cand.promo {
            sqlx::query(
                "UPDATE promos SET slots_used = slots_used + 1 WHERE id = ? AND site_id = ?",
            )
            .bind(&p.id)
            .bind(&ctx.site.id)
            .execute(&mut *conn)
            .await?;
            promo_amounts.push((p.id.clone(), *amount));
        }
    }
    if c.chosen
        .iter()
        .any(|(cand, _)| cand.source == DiscountSource::Code)
        && let Some(cid) = &c.code_id
    {
        sqlx::query(
            "UPDATE codes SET uses = uses + 1 WHERE id = ? AND site_id = ? AND kind = 'promo'",
        )
        .bind(cid)
        .bind(&ctx.site.id)
        .execute(&mut *conn)
        .await?;
    }
    let discount_total = c.discount_total();
    Ok(ConversionEval {
        promo_amounts,
        code_id: c.code_id.clone(),
        affiliate_id: c.affiliate_id.clone(),
        subtotal: c.subtotal,
        discount_total,
        total: (c.subtotal - discount_total).max(0),
        warnings: c.rejected.iter().map(warning_for).collect(),
    })
}

/// Held quotes past `expires_at` become expired. Called by the worker every 60 s.
pub async fn release_expired(db: &Db, now: i64) -> Result<u64> {
    let r = sqlx::query(
        "UPDATE quotes SET status = 'expired' WHERE status = 'held' AND expires_at <= ?",
    )
    .bind(now)
    .execute(&db.write)
    .await?;
    Ok(r.rows_affected())
}

/// On refund: `slots_used - 1` for each `conversion_promos` row and `codes.uses - 1`.
pub async fn refund_release(
    conn: &mut SqliteConnection,
    site_id: &str,
    conversion_id: &str,
) -> Result<()> {
    let conv = sqlx::query("SELECT code_id FROM conversions WHERE id = ? AND site_id = ?")
        .bind(conversion_id)
        .bind(site_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(Error::NotFound)?;
    let code_id: Option<String> = conv.try_get("code_id")?;
    let promo_ids: Vec<String> =
        sqlx::query_scalar("SELECT promo_id FROM conversion_promos WHERE conversion_id = ?")
            .bind(conversion_id)
            .fetch_all(&mut *conn)
            .await?;
    for pid in &promo_ids {
        sqlx::query(
            "UPDATE promos SET slots_used = MAX(slots_used - 1, 0) WHERE id = ? AND site_id = ?",
        )
        .bind(pid)
        .bind(site_id)
        .execute(&mut *conn)
        .await?;
    }
    if let Some(cid) = code_id
        && !promo_ids.is_empty()
    {
        sqlx::query(
            "UPDATE codes SET uses = MAX(uses - 1, 0) WHERE id = ? AND site_id = ? AND kind = 'promo'",
        )
        .bind(cid)
        .bind(site_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}
