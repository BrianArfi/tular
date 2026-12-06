//! Program, affiliates, conversions, commissions, payouts, templates, webhooks, stats, customers.
use super::{
    common::{ApiJson, ApiJsonOpt, ApiPath, ApiQuery, ListQuery},
    errors::Errors,
    extract::SecretSite,
    public::IdPath,
    svc,
};
use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use tular_core::Page;
use tular_referral::{
    Affiliate, AffiliatePatch, AffiliateStatus, Commission, CommissionFilter, CommissionStatus,
    Conversion, ConversionInput, ConversionResult, ConversionSource, ConversionStatus,
    CreatedAffiliate, CreatedWebhook, NewAffiliate, Overview, Payout, PayoutStatus, Program,
    ProgramInput, Referral, Rendered, Template, TemplateInput, TemplateKind, Webhook, affiliates,
    commissions, conversions, program, templates, webhooks,
};
use utoipa::{IntoParams, ToSchema};

// ------------------------------------------------------------------ program

#[utoipa::path(
    get, path = "/v1/program", tag = "program",
    summary = "Get the referral program (404 `program_not_configured` until it is created)",
    responses((status = 200, body = Program), Errors),
    security(("bearer" = []))
)]
pub async fn get_program(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
) -> AppResult<Json<Program>> {
    match program::get(&state.db, &ctx).await? {
        Some(p) => Ok(Json(p)),
        None => Err(AppError::new(
            StatusCode::NOT_FOUND,
            "program_not_configured",
            "no referral program yet, PUT /v1/program to create one",
        )),
    }
}

#[utoipa::path(
    put, path = "/v1/program", tag = "program",
    summary = "Create or update the referral program",
    description = "Upsert: a new program starts from defaults, then the given fields apply. Percent values are basis points (2000 = 20%).",
    request_body = ProgramInput,
    responses((status = 200, body = Program), Errors),
    security(("bearer" = []))
)]
pub async fn put_program(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<ProgramInput>,
) -> AppResult<Json<Program>> {
    Ok(Json(program::upsert(&state.db, &ctx, input).await?))
}

// ------------------------------------------------------------------ affiliates

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AffiliateListQuery {
    pub status: Option<AffiliateStatus>,
    /// Search name, email, phone or code.
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/affiliates", tag = "affiliates",
    summary = "List affiliates",
    params(AffiliateListQuery),
    responses((status = 200, body = Page<Affiliate>), Errors),
    security(("bearer" = []))
)]
pub async fn list_affiliates(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<AffiliateListQuery>,
) -> AppResult<Json<Page<Affiliate>>> {
    Ok(Json(
        svc::affiliates_list(
            &state,
            &ctx,
            q.status,
            q.q.as_deref(),
            q.limit,
            q.cursor.as_deref(),
        )
        .await?,
    ))
}

#[utoipa::path(
    post, path = "/v1/affiliates", tag = "affiliates",
    summary = "Create an affiliate",
    description = "Returns the portal URL (contains the secret token, shown once) and the share kit.",
    request_body = NewAffiliate,
    responses((status = 201, body = CreatedAffiliate), Errors),
    security(("bearer" = []))
)]
pub async fn create_affiliate(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<NewAffiliate>,
) -> AppResult<(StatusCode, Json<CreatedAffiliate>)> {
    let made = svc::affiliate_create(&state, &ctx, input).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

#[utoipa::path(
    get, path = "/v1/affiliates/{id}", tag = "affiliates",
    summary = "Get an affiliate with stats",
    params(IdPath),
    responses((status = 200, body = Affiliate), Errors),
    security(("bearer" = []))
)]
pub async fn get_affiliate(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<Affiliate>> {
    Ok(Json(svc::affiliate_get(&state, &ctx, &p.id).await?))
}

#[utoipa::path(
    patch, path = "/v1/affiliates/{id}", tag = "affiliates",
    summary = "Update name, status or commission overrides of an affiliate",
    params(IdPath),
    request_body = AffiliatePatch,
    responses((status = 200, body = Affiliate), Errors),
    security(("bearer" = []))
)]
pub async fn update_affiliate(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(patch): ApiJson<AffiliatePatch>,
) -> AppResult<Json<Affiliate>> {
    Ok(Json(
        svc::affiliate_update(&state, &ctx, &p.id, patch).await?,
    ))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PortalLink {
    /// New portal URL. The old one stops working.
    pub portal_url: String,
}

#[utoipa::path(
    post, path = "/v1/affiliates/{id}/rotate-portal-link", tag = "affiliates",
    summary = "Rotate the affiliate's portal token and return the new link",
    params(IdPath),
    responses((status = 200, body = PortalLink), Errors),
    security(("bearer" = []))
)]
pub async fn rotate_portal(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<PortalLink>> {
    let portal_url = affiliates::rotate_portal(&state.db, &state.cfg, &ctx, &p.id).await?;
    Ok(Json(PortalLink { portal_url }))
}

#[utoipa::path(
    get, path = "/v1/affiliates/{id}/referrals", tag = "affiliates",
    summary = "Referrals of an affiliate (buyer names masked)",
    params(IdPath, ListQuery),
    responses((status = 200, body = Page<Referral>), Errors),
    security(("bearer" = []))
)]
pub async fn affiliate_referrals(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> AppResult<Json<Page<Referral>>> {
    // Existence and tenant check first (NotFound for other sites' affiliates).
    affiliates::get(&state.db, &ctx, &p.id).await?;
    let limit = tular_core::page::clamp_limit(q.limit);
    // Fetch everything up to a generous cap and page by offset.
    let all = affiliates::referrals(&state.db, &ctx.site.id, &p.id, 1000).await?;
    Ok(Json(svc::page_of_vec(
        all,
        Some(limit),
        q.cursor.as_deref(),
    )))
}

// ------------------------------------------------------------------ conversions

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConversionListQuery {
    pub status: Option<ConversionStatus>,
    pub affiliate_id: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/conversions", tag = "conversions",
    summary = "List conversions (orders)",
    params(ConversionListQuery),
    responses((status = 200, body = Page<Conversion>), Errors),
    security(("bearer" = []))
)]
pub async fn list_conversions(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<ConversionListQuery>,
) -> AppResult<Json<Page<Conversion>>> {
    let limit = tular_core::page::clamp_limit(q.limit);
    Ok(Json(
        conversions::list(
            &state.db,
            &ctx,
            q.status,
            q.affiliate_id.as_deref(),
            limit,
            q.cursor.as_deref(),
        )
        .await?,
    ))
}

#[utoipa::path(
    post, path = "/v1/conversions", tag = "conversions",
    summary = "Record a paid order",
    description = "Idempotent on `order_id`: a replay returns the stored conversion with HTTP 200 and `created: false`, a new order is 201. Pass the `quote_id` of a reserved quote to consume its slots, or `code` / `ref` for attribution.",
    request_body = ConversionInput,
    responses((status = 201, body = ConversionResult), (status = 200, body = ConversionResult, description = "Idempotent replay"), Errors),
    security(("bearer" = []))
)]
pub async fn record_conversion(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<ConversionInput>,
) -> AppResult<(StatusCode, Json<ConversionResult>)> {
    let res = svc::record_conversion(&state, &ctx, input, ConversionSource::Api).await?;
    let status = if res.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(res)))
}

#[utoipa::path(
    get, path = "/v1/conversions/{id}", tag = "conversions",
    summary = "Get a conversion",
    params(IdPath),
    responses((status = 200, body = Conversion), Errors),
    security(("bearer" = []))
)]
pub async fn get_conversion(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<Conversion>> {
    Ok(Json(conversions::get(&state.db, &ctx, &p.id).await?))
}

#[utoipa::path(
    post, path = "/v1/conversions/{id}/refund", tag = "conversions",
    summary = "Refund a conversion: reverse commissions and release promo slots",
    params(IdPath),
    responses((status = 200, body = Conversion), Errors),
    security(("bearer" = []))
)]
pub async fn refund_conversion(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<Conversion>> {
    Ok(Json(conversions::refund(&state.db, &ctx, &p.id).await?))
}

// ------------------------------------------------------------------ commissions

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CommissionListQuery {
    pub status: Option<CommissionStatus>,
    pub affiliate_id: Option<String>,
    pub conversion_id: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/commissions", tag = "commissions",
    summary = "List commissions",
    params(CommissionListQuery),
    responses((status = 200, body = Page<Commission>), Errors),
    security(("bearer" = []))
)]
pub async fn list_commissions(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<CommissionListQuery>,
) -> AppResult<Json<Page<Commission>>> {
    let limit = tular_core::page::clamp_limit(q.limit);
    let filter = CommissionFilter {
        status: q.status,
        affiliate_id: q.affiliate_id,
        conversion_id: q.conversion_id,
    };
    Ok(Json(
        commissions::list(&state.db, &ctx, filter, limit, q.cursor.as_deref()).await?,
    ))
}

// ------------------------------------------------------------------ payouts

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PayoutListQuery {
    pub status: Option<PayoutStatus>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/payouts", tag = "payouts",
    summary = "List payouts with the affiliate's payout destination",
    params(PayoutListQuery),
    responses((status = 200, body = Page<Payout>), Errors),
    security(("bearer" = []))
)]
pub async fn list_payouts(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<PayoutListQuery>,
) -> AppResult<Json<Page<Payout>>> {
    Ok(Json(
        svc::payouts_list(&state, &ctx, q.status, q.limit, q.cursor.as_deref()).await?,
    ))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct PayoutNote {
    /// Free text, for example the transfer reference.
    pub note: Option<String>,
}

#[utoipa::path(
    post, path = "/v1/payouts/{id}/mark-paid", tag = "payouts",
    summary = "Mark a requested payout as paid",
    params(IdPath),
    request_body(content = PayoutNote, description = "Optional note"),
    responses((status = 200, body = Payout), Errors),
    security(("bearer" = []))
)]
pub async fn mark_paid(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJsonOpt(body): ApiJsonOpt<PayoutNote>,
) -> AppResult<Json<Payout>> {
    let note = body.and_then(|b| b.note).unwrap_or_default();
    Ok(Json(
        svc::payout_mark_paid(&state, &ctx, &p.id, &note).await?,
    ))
}

#[utoipa::path(
    post, path = "/v1/payouts/{id}/reject", tag = "payouts",
    summary = "Reject a requested payout; its commissions return to approved",
    params(IdPath),
    request_body(content = PayoutNote, description = "Optional note"),
    responses((status = 200, body = Payout), Errors),
    security(("bearer" = []))
)]
pub async fn reject_payout(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJsonOpt(body): ApiJsonOpt<PayoutNote>,
) -> AppResult<Json<Payout>> {
    let note = body.and_then(|b| b.note).unwrap_or_default();
    Ok(Json(svc::payout_reject(&state, &ctx, &p.id, &note).await?))
}

// ------------------------------------------------------------------ templates

#[derive(Debug, Deserialize, IntoParams)]
pub struct KindPath {
    /// `share`, `thank_you_email`, `reminder_email`, `payout_paid_email` or `portal_link_email`.
    pub kind: TemplateKind,
}

#[utoipa::path(
    get, path = "/v1/templates", tag = "templates",
    summary = "List the five message templates (defaults unless overridden)",
    responses((status = 200, body = Page<Template>), Errors),
    security(("bearer" = []))
)]
pub async fn list_templates(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
) -> AppResult<Json<Page<Template>>> {
    Ok(Json(Page::new(
        templates::list(&state.db, &ctx).await?,
        None,
    )))
}

#[utoipa::path(
    put, path = "/v1/templates/{kind}", tag = "templates",
    summary = "Override a template",
    params(KindPath),
    request_body = TemplateInput,
    responses((status = 200, body = Template), Errors),
    security(("bearer" = []))
)]
pub async fn put_template(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<KindPath>,
    ApiJson(input): ApiJson<TemplateInput>,
) -> AppResult<Json<Template>> {
    Ok(Json(
        templates::upsert(&state.db, &ctx, p.kind, input).await?,
    ))
}

#[utoipa::path(
    delete, path = "/v1/templates/{kind}", tag = "templates",
    summary = "Reset a template to its default; returns the default",
    params(KindPath),
    responses((status = 200, body = Template), Errors),
    security(("bearer" = []))
)]
pub async fn reset_template(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<KindPath>,
) -> AppResult<Json<Template>> {
    Ok(Json(svc::template_reset(&state, &ctx, p.kind).await?))
}

#[utoipa::path(
    post, path = "/v1/templates/{kind}/preview", tag = "templates",
    summary = "Render a template with sample data, optionally with unsaved edits",
    params(KindPath),
    request_body(content = TemplateInput, description = "Optional unsaved edits"),
    responses((status = 200, body = Rendered), Errors),
    security(("bearer" = []))
)]
pub async fn preview_template(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<KindPath>,
    ApiJsonOpt(input): ApiJsonOpt<TemplateInput>,
) -> AppResult<Json<Rendered>> {
    Ok(Json(
        templates::preview(&state.db, &state.cfg, &ctx, p.kind, input).await?,
    ))
}

// ------------------------------------------------------------------ webhooks

#[utoipa::path(
    get, path = "/v1/webhooks", tag = "webhooks",
    summary = "List webhooks",
    params(ListQuery),
    responses((status = 200, body = Page<Webhook>), Errors),
    security(("bearer" = []))
)]
pub async fn list_webhooks(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> AppResult<Json<Page<Webhook>>> {
    Ok(Json(
        svc::webhooks_list(&state, &ctx, q.limit, q.cursor.as_deref()).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewWebhook {
    /// https URL (https is required on the hosted server).
    pub url: String,
    /// Event names, default `["*"]`. Known: conversion.created, conversion.refunded, affiliate.created, commission.approved, payout.paid, reminder.due.
    pub events: Option<Vec<String>>,
}

#[utoipa::path(
    post, path = "/v1/webhooks", tag = "webhooks",
    summary = "Create a webhook; the signing secret is returned here",
    description = "Deliveries are signed: `Tular-Signature: t=<unix>,v1=<hex hmac_sha256(secret, \"<t>.<body>\")>`.",
    request_body = NewWebhook,
    responses((status = 201, body = CreatedWebhook), Errors),
    security(("bearer" = []))
)]
pub async fn create_webhook(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<NewWebhook>,
) -> AppResult<(StatusCode, Json<CreatedWebhook>)> {
    let made = webhooks::create(
        &state.db,
        &state.cfg,
        &state.secrets,
        &ctx,
        &input.url,
        input.events.unwrap_or_default(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(made)))
}

#[utoipa::path(
    delete, path = "/v1/webhooks/{id}", tag = "webhooks",
    summary = "Delete a webhook",
    params(IdPath),
    responses((status = 204, description = "Deleted"), Errors),
    security(("bearer" = []))
)]
pub async fn delete_webhook(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<StatusCode> {
    webhooks::delete(&state.db, &ctx, &p.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ stats and customers

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatsQuery {
    /// RFC 3339 or YYYY-MM-DD. Default: 30 days before `to`.
    pub from: Option<String>,
    /// RFC 3339 or YYYY-MM-DD (a bare date means end of that day). Default: now.
    pub to: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/stats", tag = "stats",
    summary = "Overview: revenue, orders, clicks, commissions, top affiliates, promos, daily series",
    params(StatsQuery),
    responses((status = 200, body = Overview), Errors),
    security(("bearer" = []))
)]
pub async fn stats(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<StatsQuery>,
) -> AppResult<Json<Overview>> {
    Ok(Json(
        svc::stats_overview(&state, &ctx, q.from.as_deref(), q.to.as_deref()).await?,
    ))
}

#[utoipa::path(
    delete, path = "/v1/customers/{id}", tag = "customers",
    summary = "Anonymize a customer (data-subject request)",
    description = "Clears email and phone and renames to \"Dihapus\". Order and commission rows stay.",
    params(IdPath),
    responses((status = 204, description = "Anonymized"), Errors),
    security(("bearer" = []))
)]
pub async fn delete_customer(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<StatusCode> {
    svc::customer_anonymize(&state, &ctx, &p.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
