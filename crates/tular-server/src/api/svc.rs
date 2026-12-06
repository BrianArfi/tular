//! Glue shared by the REST handlers and the MCP tools. Everything here calls the same
//! `tular_core` / `tular_promo` / `tular_referral` services, so both surfaces behave identically.
use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use axum::http::StatusCode;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tular_core::{
    Account, AccountCtx, ApiKeyInfo, Error, KeyKind, Page, Plan, Product, Site, SiteCtx, accounts,
    audit, auth, invalid, limits, products, sites, time,
};
use tular_promo::{Promo, PromoStatus, QuoteInput, QuoteMode, QuoteResult, pricing, promos};
use tular_referral::{
    Affiliate, AffiliatePatch, AffiliateSource, AffiliateStatus, Attribution, ConversionInput,
    ConversionResult, ConversionSource, NewAffiliate, Overview, Payout, PayoutStatus,
    ProgramStatus, RateType, Template, TemplateKind, Webhook, affiliates, conversions, payouts,
    program, stats, templates, webhooks,
};
use utoipa::ToSchema;

// ------------------------------------------------------------------ paging

/// Offset cursor for services that return a plain `Vec` (the cursor is the next offset).
pub fn page_of_vec<T>(items: Vec<T>, limit: Option<i64>, cursor: Option<&str>) -> Page<T> {
    let limit = tular_core::page::clamp_limit(limit) as usize;
    let offset = cursor
        .and_then(|c| c.parse::<usize>().ok())
        .unwrap_or(0)
        .min(items.len());
    let total = items.len();
    let data: Vec<T> = items.into_iter().skip(offset).take(limit).collect();
    let next = offset + data.len();
    Page::new(data, (next < total).then(|| next.to_string()))
}

// ------------------------------------------------------------------ site ctx

/// Site context for an account key acting on one of its sites.
pub async fn site_for_account(
    state: &AppState,
    actx: &AccountCtx,
    site_ref: &str,
) -> AppResult<SiteCtx> {
    let site = sites::resolve(&state.db, &actx.account, site_ref).await?;
    Ok(SiteCtx {
        site,
        account: actx.account.clone(),
        actor: actx.actor.clone(),
        key_kind: Some(KeyKind::Ak),
    })
}

// ------------------------------------------------------------------ config

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PublicSiteInfo {
    pub name: String,
    pub slug: String,
    pub url: String,
    pub currency: String,
    pub currency_exponent: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PublicProgram {
    pub status: ProgramStatus,
    pub cookie_days: i64,
    pub attribution: Attribution,
    pub buyer_discount_type: RateType,
    /// Basis points when `buyer_discount_type` is `percent`, minor units when `fixed`.
    pub buyer_discount_value: i64,
    pub buyer_discount_max: Option<i64>,
    pub buyer_discount_stackable: bool,
    pub open_signup: bool,
}

/// Public site configuration for the widget (`GET /v1/config`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ConfigResponse {
    pub site: PublicSiteInfo,
    /// Site language (`id` or `en`): the widget picks its built-in texts from it.
    pub locale: tular_core::Locale,
    pub branding: bool,
    /// Days the widget keeps the referral cookie (30 when no program exists).
    pub cookie_days: i64,
    pub attribution: Attribution,
    pub program: Option<PublicProgram>,
}

pub async fn config(state: &AppState, ctx: &SiteCtx) -> AppResult<ConfigResponse> {
    let prog = program::get(&state.db, ctx).await?;
    let (cookie_days, attribution) = prog
        .as_ref()
        .map(|p| (p.cookie_days, p.attribution))
        .unwrap_or((30, Attribution::LastClick));
    let program = prog.map(|p| PublicProgram {
        status: p.status,
        cookie_days: p.cookie_days,
        attribution: p.attribution,
        buyer_discount_type: p.buyer_discount_type,
        buyer_discount_value: p.buyer_discount_value,
        buyer_discount_max: p.buyer_discount_max,
        buyer_discount_stackable: p.buyer_discount_stackable,
        open_signup: p.open_signup,
    });
    Ok(ConfigResponse {
        locale: ctx.site.locale,
        site: PublicSiteInfo {
            name: ctx.site.name.clone(),
            slug: ctx.site.slug.clone(),
            url: ctx.site.url.clone(),
            currency: ctx.site.currency.clone(),
            currency_exponent: ctx.site.currency_exponent,
        },
        branding: limits::branding_on(&state.cfg, &ctx.account, &ctx.site),
        cookie_days,
        attribution,
        program,
    })
}

// ------------------------------------------------------------------ quote

pub async fn quote(state: &AppState, ctx: &SiteCtx, input: QuoteInput) -> AppResult<QuoteResult> {
    let reserve = input.reserve.unwrap_or(false);
    if reserve && ctx.key_kind == Some(KeyKind::Pk) {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "reserve_requires_secret_key",
            "reserve needs a secret or account key",
        ));
    }
    let mode = if reserve {
        QuoteMode::Reserve
    } else {
        QuoteMode::Preview
    };
    Ok(pricing::quote(&state.db, &state.cfg, ctx, input, mode).await?)
}

// ------------------------------------------------------------------ products

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ProductPatch {
    pub name: Option<String>,
    /// Minor units (IDR: rupiah).
    pub price: Option<i64>,
    pub active: Option<bool>,
}

pub async fn product_patch(
    state: &AppState,
    ctx: &SiteCtx,
    id: &str,
    patch: ProductPatch,
) -> AppResult<Product> {
    let current = products::list(&state.db, ctx)
        .await?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or(Error::NotFound)?;
    let input = products::ProductInput {
        sku: current.sku,
        name: patch.name.unwrap_or(current.name),
        price: patch.price.unwrap_or(current.price),
        active: Some(patch.active.unwrap_or(current.active)),
    };
    Ok(products::upsert(&state.db, ctx, input).await?)
}

// ------------------------------------------------------------------ promos

pub async fn promos_list(
    state: &AppState,
    ctx: &SiteCtx,
    status: Option<PromoStatus>,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> AppResult<Page<Promo>> {
    let all = promos::list(&state.db, ctx, status).await?;
    Ok(page_of_vec(all, limit, cursor))
}

// ------------------------------------------------------------------ affiliates

pub async fn affiliates_list(
    state: &AppState,
    ctx: &SiteCtx,
    status: Option<AffiliateStatus>,
    q: Option<&str>,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> AppResult<Page<Affiliate>> {
    let limit = tular_core::page::clamp_limit(limit);
    let mut page = affiliates::list(&state.db, ctx, status, q, limit, cursor).await?;
    page.data = page
        .data
        .into_iter()
        .map(|a| affiliates::with_base(&state.cfg, a))
        .collect();
    Ok(page)
}

pub async fn affiliate_get(state: &AppState, ctx: &SiteCtx, id: &str) -> AppResult<Affiliate> {
    let a = affiliates::get(&state.db, ctx, id).await?;
    Ok(affiliates::with_base(&state.cfg, a))
}

pub async fn affiliate_update(
    state: &AppState,
    ctx: &SiteCtx,
    id: &str,
    patch: AffiliatePatch,
) -> AppResult<Affiliate> {
    let a = affiliates::update(&state.db, ctx, id, patch).await?;
    Ok(affiliates::with_base(&state.cfg, a))
}

pub async fn affiliate_create(
    state: &AppState,
    ctx: &SiteCtx,
    input: NewAffiliate,
) -> AppResult<tular_referral::CreatedAffiliate> {
    Ok(affiliates::create(
        &state.db,
        &state.cfg,
        &state.secrets,
        ctx,
        input,
        AffiliateSource::Api,
    )
    .await?)
}

// ------------------------------------------------------------------ conversions

pub async fn record_conversion(
    state: &AppState,
    ctx: &SiteCtx,
    input: ConversionInput,
    source: ConversionSource,
) -> AppResult<ConversionResult> {
    Ok(conversions::record(&state.db, &state.cfg, &state.secrets, ctx, input, source).await?)
}

// ------------------------------------------------------------------ payouts

pub async fn payouts_list(
    state: &AppState,
    ctx: &SiteCtx,
    status: Option<PayoutStatus>,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> AppResult<Page<Payout>> {
    let limit = tular_core::page::clamp_limit(limit);
    Ok(
        payouts::list_with_destination(&state.db, &state.secrets, ctx, status, limit, cursor)
            .await?,
    )
}

pub async fn payout_mark_paid(
    state: &AppState,
    ctx: &SiteCtx,
    id: &str,
    note: &str,
) -> AppResult<Payout> {
    payouts::mark_paid(&state.db, ctx, id, note).await?;
    Ok(payouts::get_with_destination(&state.db, &state.secrets, ctx, id).await?)
}

pub async fn payout_reject(
    state: &AppState,
    ctx: &SiteCtx,
    id: &str,
    note: &str,
) -> AppResult<Payout> {
    payouts::reject(&state.db, ctx, id, note).await?;
    Ok(payouts::get_with_destination(&state.db, &state.secrets, ctx, id).await?)
}

// ------------------------------------------------------------------ templates

pub async fn template_reset(
    state: &AppState,
    ctx: &SiteCtx,
    kind: TemplateKind,
) -> AppResult<Template> {
    templates::reset(&state.db, ctx, kind).await?;
    Ok(templates::defaults_for(ctx.site.locale, kind))
}

// ------------------------------------------------------------------ webhooks

pub async fn webhooks_list(
    state: &AppState,
    ctx: &SiteCtx,
    limit: Option<i64>,
    cursor: Option<&str>,
) -> AppResult<Page<Webhook>> {
    let all = webhooks::list(&state.db, ctx).await?;
    Ok(page_of_vec(all, limit, cursor))
}

// ------------------------------------------------------------------ stats

fn parse_moment(raw: &str, end_of_day: bool) -> Result<i64, Error> {
    let raw = raw.trim();
    let bad = |_| {
        invalid(
            "from",
            "invalid_date",
            "use an RFC 3339 timestamp or a YYYY-MM-DD date",
        )
    };
    if raw.len() == 10 {
        let suffix = if end_of_day {
            "T23:59:59Z"
        } else {
            "T00:00:00Z"
        };
        return time::parse_rfc3339(&format!("{raw}{suffix}")).map_err(bad);
    }
    time::parse_rfc3339(raw).map_err(bad)
}

/// Overview for `[from, to]`; default is the last 30 days. Accepts RFC 3339 or `YYYY-MM-DD`.
pub async fn stats_overview(
    state: &AppState,
    ctx: &SiteCtx,
    from: Option<&str>,
    to: Option<&str>,
) -> AppResult<Overview> {
    let to_ts = match to {
        Some(v) if !v.trim().is_empty() => parse_moment(v, true)?,
        _ => time::now(),
    };
    let from_ts = match from {
        Some(v) if !v.trim().is_empty() => parse_moment(v, false)?,
        _ => to_ts - 30 * 86_400,
    };
    if from_ts > to_ts {
        return Err(invalid("from", "invalid_range", "from must not be after to").into());
    }
    Ok(stats::overview(&state.db, ctx, from_ts, to_ts).await?)
}

// ------------------------------------------------------------------ customers

/// Data-subject deletion: null email and phone, name becomes "Dihapus". Affiliate rows linked to
/// the customer are scrubbed the same way. The sales rows stay (they are the merchant's books).
pub async fn customer_anonymize(state: &AppState, ctx: &SiteCtx, id: &str) -> AppResult<()> {
    let mut tx = state.db.write.begin().await.map_err(Error::from)?;
    let res = sqlx::query(
        "UPDATE customers SET email = NULL, phone = NULL, name = 'Dihapus' WHERE id = ? AND site_id = ?",
    )
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await
    .map_err(Error::from)?;
    if res.rows_affected() == 0 {
        return Err(Error::NotFound.into());
    }
    sqlx::query(
        "UPDATE affiliates SET email = NULL, phone = NULL, name = 'Dihapus' WHERE customer_id = ? AND site_id = ?",
    )
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await
    .map_err(Error::from)?;
    tx.commit().await.map_err(Error::from)?;
    audit::log(
        &state.db,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "customer.anonymized",
        Some(id),
        serde_json::json!({}),
    )
    .await?;
    Ok(())
}

// ------------------------------------------------------------------ account level

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Me {
    pub account: Account,
    /// Effective plan (always `selfhost` on self-hosted servers).
    pub plan: Plan,
    pub limits: limits::Limits,
    pub usage: limits::Usage,
    pub sites: Vec<Site>,
    /// Kind of the key that made this call.
    pub key_kind: KeyKind,
}

pub async fn me(state: &AppState, account: &Account, key: &ApiKeyInfo) -> AppResult<Me> {
    let plan = accounts::effective_plan(account, &state.cfg);
    let all = sites::list(&state.db, &account.id).await?;
    let visible = match (&key.kind, &key.site_id) {
        (KeyKind::Ak, _) => all,
        (_, Some(site_id)) => all.into_iter().filter(|s| &s.id == site_id).collect(),
        _ => vec![],
    };
    Ok(Me {
        account: account.clone(),
        plan,
        limits: limits::for_plan(plan),
        usage: limits::usage(&state.db, account).await?,
        sites: visible,
        key_kind: key.kind,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct NewKey {
    /// `pk` (public, browser safe) or `sk` (secret, server only).
    pub kind: KeyKind,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CreatedKey {
    pub key: ApiKeyInfo,
    /// The raw key. Shown once, store it now.
    pub raw: String,
}

pub async fn key_create(
    state: &AppState,
    actx: &AccountCtx,
    site_ref: &str,
    input: NewKey,
) -> AppResult<CreatedKey> {
    if input.kind == KeyKind::Ak {
        return Err(invalid(
            "kind",
            "invalid_kind",
            "only pk and sk keys can be created for a site",
        )
        .into());
    }
    let site = sites::resolve(&state.db, &actx.account, site_ref).await?;
    let name = input.name.unwrap_or_default();
    let (key, raw) = auth::create_key(
        &state.db,
        &actx.account.id,
        Some(&site.id),
        input.kind,
        name.trim(),
    )
    .await?;
    audit::log(
        &state.db,
        Some(&actx.account.id),
        Some(&site.id),
        &actx.actor,
        "key.created",
        Some(&key.id),
        serde_json::json!({"kind": key.kind}),
    )
    .await?;
    Ok(CreatedKey { key, raw })
}
