//! Browser-facing endpoints (pk keys; sk/ak also work from servers) and signup.
use super::{
    common::{ApiJson, ApiPath, ApiQuery, ClientInfo, PkSite},
    svc::{self, ConfigResponse},
};
use crate::{app::AppState, error::AppResult};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};
use serde::{Deserialize, Serialize};
use tular_core::{Error, Locale, accounts, phone};
use tular_promo::{QuoteInput, QuoteResult, Slots, promos};
use tular_referral::{ClickSource, ShareKit, affiliates, clicks};
use utoipa::{IntoParams, ToSchema};

use super::errors::Errors;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ConfigQuery {
    /// Page the widget runs on (origin and path, no query). Sent by `w.js`.
    pub page: Option<String>,
}

/// `page` counts only from a browser on that same origin.
fn page_of_origin<'a>(headers: &HeaderMap, page: Option<&'a str>) -> Option<&'a str> {
    let page = page?;
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?;
    let own = url::Url::parse(page).ok()?.origin().ascii_serialization();
    own.eq_ignore_ascii_case(origin.trim()).then_some(page)
}

#[utoipa::path(
    get, path = "/v1/config", tag = "browser",
    summary = "Public site and program settings for the widget",
    params(ConfigQuery),
    responses((status = 200, body = ConfigResponse), Errors),
    security(("bearer" = []))
)]
pub async fn config(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
    headers: HeaderMap,
    ApiQuery(q): ApiQuery<ConfigQuery>,
) -> AppResult<Json<ConfigResponse>> {
    if ctx.key_kind == Some(tular_core::KeyKind::Pk)
        && let Some(page) = page_of_origin(&headers, q.page.as_deref())
        && let Err(e) = tular_referral::program::note_widget(&state.db, &ctx, page).await
    {
        // Never fail the widget over bookkeeping.
        tracing::warn!("note_widget failed: {e}");
    }
    Ok(Json(svc::config(&state, &ctx).await?))
}

#[utoipa::path(
    post, path = "/v1/quote", tag = "browser",
    summary = "Price an order with every applicable discount",
    description = "Preview mode never writes. `reserve: true` holds promo slots for `checkout_ref` and needs a secret or account key (a pk key gets 403 `reserve_requires_secret_key`).",
    request_body = QuoteInput,
    responses((status = 200, body = QuoteResult), Errors),
    security(("bearer" = []))
)]
pub async fn quote(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
    ApiJson(input): ApiJson<QuoteInput>,
) -> AppResult<Json<QuoteResult>> {
    Ok(Json(svc::quote(&state, &ctx, input).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct IdPath {
    /// Promo id (`prm_...`).
    pub id: String,
}

#[utoipa::path(
    get, path = "/v1/promos/{id}/slots", tag = "browser",
    summary = "Live slot counter of a promo",
    params(IdPath),
    responses((status = 200, body = Slots), Errors),
    security(("bearer" = []))
)]
pub async fn slots(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<Slots>> {
    Ok(Json(promos::slots(&state.db, &ctx, &p.id).await?))
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct ClickBody {
    /// Affiliate code from the `?ref=` parameter.
    #[serde(rename = "ref")]
    pub r#ref: String,
    /// Page the visitor came from, optional.
    pub referer: Option<String>,
}

#[utoipa::path(
    post, path = "/v1/track/click", tag = "browser",
    summary = "Record a referral click (once per visitor, affiliate and UTC day)",
    request_body = ClickBody,
    responses((status = 204, description = "Recorded or ignored (unknown code)"), Errors),
    security(("bearer" = []))
)]
pub async fn track_click(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
    client: ClientInfo,
    ApiJson(body): ApiJson<ClickBody>,
) -> AppResult<StatusCode> {
    // Unknown and blocked codes are silently ignored (no probing of affiliate codes).
    clicks::track(
        &state.db,
        &state.secrets,
        &ctx.site,
        &body.r#ref,
        &client.ip,
        &client.ua,
        ClickSource::Widget,
        body.referer.as_deref(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ShareKitQuery {
    /// The affiliate's share token.
    pub token: String,
}

#[utoipa::path(
    get, path = "/v1/share-kit", tag = "browser",
    summary = "Share kit (message and share links) for an affiliate share token",
    params(ShareKitQuery),
    responses((status = 200, body = ShareKit), Errors),
    security(("bearer" = []))
)]
pub async fn share_kit(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
    ApiQuery(q): ApiQuery<ShareKitQuery>,
) -> AppResult<Json<ShareKit>> {
    Ok(Json(
        affiliates::by_share_token(&state.db, &state.cfg, &ctx.site.id, &q.token).await?,
    ))
}

// ------------------------------------------------------------------ signup

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct SignupBody {
    pub email: String,
    pub name: Option<String>,
    /// WhatsApp number, any common format.
    pub wa: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SignupAccepted {
    pub status: String,
    pub message: String,
}

#[utoipa::path(
    post, path = "/v1/signup", tag = "account",
    summary = "Sign up or log in with a magic link",
    description = "Always answers 202 for a well formed request, whether or not the email already exists (no account enumeration). The magic link goes to the email address. Rate limited to 10 per minute per IP and 3 login emails per address per 15 minutes (extra requests still answer 202 but send nothing).",
    request_body = SignupBody,
    responses((status = 202, body = SignupAccepted), Errors)
)]
pub async fn signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<SignupBody>,
) -> AppResult<(StatusCode, Json<SignupAccepted>)> {
    // Validates the address; a malformed one is the only visible failure.
    let email = accounts::normalize_email(&body.email)?;
    let locale = Locale::negotiate(
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok()),
    );
    let account =
        accounts::find_or_create_with_locale(&state.db, &email, &state.cfg.admin_emails, locale)
            .await?;
    // Fill the profile only while it is still empty, so a stranger cannot rewrite it.
    let name = body.name.as_deref().map(str::trim).unwrap_or("");
    let wa = body
        .wa
        .as_deref()
        .and_then(phone::normalize)
        .unwrap_or_default();
    if account.name.is_empty() && account.wa.is_empty() && (!name.is_empty() || !wa.is_empty()) {
        let name: String = name.chars().take(100).collect();
        sqlx::query("UPDATE accounts SET name = ?, wa = ? WHERE id = ? AND name = '' AND wa = ''")
            .bind(name)
            .bind(wa)
            .bind(&account.id)
            .execute(&state.db.write)
            .await
            .map_err(Error::from)?;
    }
    crate::web::auth::send_login_mail(&state, &email).await;
    Ok((
        StatusCode::ACCEPTED,
        Json(SignupAccepted {
            status: "accepted".into(),
            message: "If the address is valid, a login link is on its way.".into(),
        }),
    ))
}
