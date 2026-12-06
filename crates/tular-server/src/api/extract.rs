//! API key extractors (contract section 4, "Principals and context").
//!
//! - [`PublicSite`]: `pk`, `sk`, or `ak` + site. `ctx.key_kind` says which one was used.
//! - [`SecretSite`]: `sk`, or `ak` + site. A `pk` is 403.
//! - [`AccountKey`]: `ak` only.
//!
//! Missing or invalid or revoked key: 401. Wrong key kind: 403. `ak` without a site: 400
//! `site_required`. `ak` with a site of another account: 404. Site selection for `ak`:
//! header `X-Tular-Site` (slug or id) or query `?site=`.
use crate::{app::AppState, error::AppError};
use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, StatusCode, request::Parts},
};
use tular_core::{
    Account, AccountCtx, Actor, ApiKeyInfo, Error, KeyKind, Principal, SiteCtx, auth, invalid,
    sites,
};

pub const SITE_HEADER: &str = "x-tular-site";

pub struct PublicSite(pub SiteCtx);
pub struct SecretSite(pub SiteCtx);
pub struct AccountKey(pub AccountCtx);

/// Raw key from `Authorization: Bearer <key>`.
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let v = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let (scheme, token) = v.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

/// Authenticate the bearer key of a request.
pub async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(Account, ApiKeyInfo), AppError> {
    let raw = bearer(headers).ok_or(Error::Unauthorized)?;
    match auth::authenticate_key(&state.db, raw).await? {
        Principal::Key { account, key } => Ok((account, key)),
        Principal::User { .. } => Err(Error::Unauthorized.into()),
    }
}

fn requested_site(parts: &Parts) -> Option<String> {
    if let Some(v) = parts
        .headers
        .get(SITE_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(v.to_string());
    }
    let q = parts.uri.query()?;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, v)| k == "site" && !v.trim().is_empty())
        .map(|(_, v)| v.trim().to_string())
}

fn forbidden(code: &str, msg: &str) -> AppError {
    AppError::new(StatusCode::FORBIDDEN, code, msg)
}

/// Resolve the site a key acts on. `allow_pk` is false for secret endpoints.
pub async fn site_ctx(
    state: &AppState,
    parts: &Parts,
    allow_pk: bool,
) -> Result<SiteCtx, AppError> {
    let (account, key) = authenticate(state, &parts.headers).await?;
    let site = match key.kind {
        KeyKind::Pk if !allow_pk => {
            return Err(forbidden(
                "secret_key_required",
                "this endpoint needs a secret or account key",
            ));
        }
        KeyKind::Pk | KeyKind::Sk => {
            let site_id = key.site_id.as_deref().ok_or(Error::Forbidden)?;
            sites::resolve(&state.db, &account, site_id).await?
        }
        KeyKind::Ak => {
            let site_ref = requested_site(parts).ok_or_else(|| {
                invalid(
                    "site",
                    "site_required",
                    "account keys need a site: send X-Tular-Site or ?site=",
                )
            })?;
            sites::resolve(&state.db, &account, &site_ref).await?
        }
    };
    Ok(SiteCtx {
        site,
        account,
        actor: Actor::Key(key.id.clone()),
        key_kind: Some(key.kind),
    })
}

impl FromRequestParts<AppState> for PublicSite {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        Ok(Self(site_ctx(state, parts, true).await?))
    }
}

impl FromRequestParts<AppState> for SecretSite {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        Ok(Self(site_ctx(state, parts, false).await?))
    }
}

impl FromRequestParts<AppState> for AccountKey {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let (account, key) = authenticate(state, &parts.headers).await?;
        if key.kind != KeyKind::Ak {
            return Err(forbidden(
                "account_key_required",
                "this endpoint needs an account key",
            ));
        }
        Ok(Self(AccountCtx {
            account,
            actor: Actor::Key(key.id),
        }))
    }
}
