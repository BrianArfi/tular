//! Browser-facing endpoints (pk keys; sk/ak also work from servers) and signup.
use super::{
    common::{ApiJson, ApiPath, ApiQuery, ClientInfo, PkSite},
    svc::{self, ConfigResponse},
};
use crate::{app::AppState, error::AppResult};
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use tular_core::{Error, accounts, auth, mail::Email, phone};
use tular_promo::{QuoteInput, QuoteResult, Slots, promos};
use tular_referral::{ClickSource, ShareKit, affiliates, clicks};
use utoipa::{IntoParams, ToSchema};

use super::errors::Errors;

#[utoipa::path(
    get, path = "/v1/config", tag = "browser",
    summary = "Public site and program settings for the widget",
    responses((status = 200, body = ConfigResponse), Errors),
    security(("bearer" = []))
)]
pub async fn config(
    State(state): State<AppState>,
    PkSite(ctx): PkSite,
) -> AppResult<Json<ConfigResponse>> {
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
    description = "Always answers 202 for a well formed request, whether or not the email already exists (no account enumeration). The magic link goes to the email address. Rate limited to 10 per minute per IP.",
    request_body = SignupBody,
    responses((status = 202, body = SignupAccepted), Errors)
)]
pub async fn signup(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<SignupBody>,
) -> AppResult<(StatusCode, Json<SignupAccepted>)> {
    // Validates the address; a malformed one is the only visible failure.
    let email = accounts::normalize_email(&body.email)?;
    let account = accounts::find_or_create(&state.db, &email, &state.cfg.admin_emails).await?;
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
    match auth::create_login_token(&state.db, &email).await {
        Ok(raw) => {
            let link = format!("{}/auth/verify?t={raw}", state.cfg.base_url);
            let mail = Email {
                to: email,
                subject: "Link masuk Tular kamu".to_string(),
                text: format!(
                    "Halo,\n\nKlik link ini buat masuk ke Tular:\n{link}\n\nLink berlaku 15 menit dan cuma bisa dipakai sekali. Kalau bukan kamu yang minta, abaikan saja email ini.\n\nTim Tular\n"
                ),
            };
            if let Err(e) = state.mailer.send(mail).await {
                tracing::error!("signup mail failed: {e}");
            }
        }
        Err(e) => tracing::error!("signup token failed: {e}"),
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(SignupAccepted {
            status: "accepted".into(),
            message: "If the address is valid, a login link is on its way.".into(),
        }),
    ))
}
