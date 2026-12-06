//! Shared extractors and middleware for the REST API: JSON-shaped rejections, client IP,
//! the browser (`pk`) extractor with origin checks, any-key extractor and the pk CORS layer.
use crate::{app::AppState, error::AppError, ratelimit};
use axum::{
    extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Query, Request},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::net::SocketAddr;
use tular_core::{Account, ApiKeyInfo, Error, KeyKind, SiteCtx};
use utoipa::IntoParams;

use super::extract::{authenticate, site_ctx};

/// `{"limit":..,"cursor":..}` query for list endpoints.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Page size, default 50, max 200.
    pub limit: Option<i64>,
    /// Opaque cursor from `next_cursor` of the previous page.
    pub cursor: Option<String>,
}

// ------------------------------------------------------------ JSON-shaped rejections

/// Like `axum::Json` but a bad body is a 400 with our error envelope.
pub struct ApiJson<T>(pub T);

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request(req: Request, state: &S) -> Result<Self, AppError> {
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(v)) => Ok(Self(v)),
            Err(e) => {
                let status = e.status();
                let (code, msg) = match status {
                    StatusCode::UNSUPPORTED_MEDIA_TYPE => (
                        "invalid_content_type",
                        "send the body as application/json".to_string(),
                    ),
                    StatusCode::PAYLOAD_TOO_LARGE => {
                        ("body_too_large", "request body is too large".to_string())
                    }
                    _ => ("invalid_json", e.body_text()),
                };
                // Missing or mistyped fields are 422 in axum; the contract says 400.
                let status = if status == StatusCode::UNPROCESSABLE_ENTITY {
                    StatusCode::BAD_REQUEST
                } else {
                    status
                };
                Err(AppError::new(status, code, &msg))
            }
        }
    }
}

pub struct ApiQuery<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppError> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(v)) => Ok(Self(v)),
            Err(e) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                &e.body_text(),
            )),
        }
    }
}

pub struct ApiPath<T>(pub T);

impl<T, S> FromRequestParts<S> for ApiPath<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppError> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(v)) => Ok(Self(v)),
            Err(e) => Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                &e.body_text(),
            )),
        }
    }
}

// ------------------------------------------------------------ client ip

/// Client IP string (honours `TULAR_TRUST_PROXY`) and user agent.
pub struct ClientInfo {
    pub ip: String,
    pub ua: String,
}

impl FromRequestParts<AppState> for ClientInfo {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>();
        let ip = ratelimit::client_ip(state.cfg.trust_proxy, &parts.headers, peer);
        let ua = parts
            .headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .chars()
            .take(300)
            .collect();
        Ok(Self {
            ip: ip.to_string(),
            ua,
        })
    }
}

// ------------------------------------------------------------ key extractors

/// Browser-facing endpoints: any key kind, but a browser call (it carries `Origin`) must use a
/// `pk` key from one of the site's allowed origins.
pub struct PkSite(pub SiteCtx);

fn norm_origin(o: &str) -> String {
    o.trim().trim_end_matches('/').to_ascii_lowercase()
}

impl FromRequestParts<AppState> for PkSite {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let ctx = site_ctx(state, parts, true).await?;
        if let Some(origin) = parts
            .headers
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
        {
            let origin = norm_origin(origin);
            let own = norm_origin(&state.cfg.base_url);
            if origin != own {
                if ctx.key_kind != Some(KeyKind::Pk) {
                    return Err(AppError::new(
                        StatusCode::FORBIDDEN,
                        "secret_key_in_browser",
                        "secret and account keys must not be used from a browser",
                    ));
                }
                let allowed = &ctx.site.allowed_origins;
                if !allowed.is_empty() && !allowed.iter().any(|a| norm_origin(a) == origin) {
                    return Err(AppError::new(
                        StatusCode::FORBIDDEN,
                        "origin_not_allowed",
                        "this origin is not in the site's allowed origins",
                    ));
                }
            }
        }
        Ok(Self(ctx))
    }
}

/// `sk` or `ak` key, no site resolution (account level calls).
pub struct SecretKey {
    pub account: Account,
    pub key: ApiKeyInfo,
}

impl FromRequestParts<AppState> for SecretKey {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let (account, key) = authenticate(state, &parts.headers).await?;
        if key.kind == KeyKind::Pk {
            return Err(AppError::new(
                StatusCode::FORBIDDEN,
                "secret_key_required",
                "this endpoint needs a secret or account key",
            ));
        }
        Ok(Self { account, key })
    }
}

// ------------------------------------------------------------ CORS for pk endpoints

fn cors_headers(res: &mut Response, origin: &HeaderValue) {
    let h = res.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
    h.append(header::VARY, HeaderValue::from_static("Origin"));
}

/// CORS for the browser endpoints. The preflight carries no key, so it echoes the origin; the
/// real request is then checked against the site's `allowed_origins` by [`PkSite`] (an
/// origin that is not allowed gets a 403 without CORS headers). Secret endpoints never go
/// through this layer, so they send no CORS headers at all.
pub async fn pk_cors(req: Request, next: Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).cloned();
    if req.method() == Method::OPTIONS {
        let mut res = StatusCode::NO_CONTENT.into_response();
        if let Some(o) = &origin {
            cors_headers(&mut res, o);
            let h = res.headers_mut();
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Authorization, Content-Type"),
            );
            h.insert(
                header::ACCESS_CONTROL_MAX_AGE,
                HeaderValue::from_static("86400"),
            );
        }
        return res;
    }
    let mut res = next.run(req).await;
    if let Some(o) = &origin {
        let denied = res.extensions().get::<AppError>().is_some_and(|e| {
            matches!(
                e.code.as_str(),
                "origin_not_allowed" | "secret_key_in_browser"
            )
        });
        if !denied {
            cors_headers(&mut res, o);
        }
    }
    res
}

/// Error for `ak` keys that did not name a site (kept here for MCP reuse).
pub fn site_required() -> Error {
    tular_core::invalid(
        "site",
        "site_required",
        "account keys need a site: pass `site` (slug or id)",
    )
}

/// Optional JSON body: an empty body is `None`, a bad one is a 400.
pub struct ApiJsonOpt<T>(pub Option<T>);

impl<T, S> FromRequest<S> for ApiJsonOpt<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request(req: Request, state: &S) -> Result<Self, AppError> {
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|e| AppError::new(e.status(), "invalid_body", &e.body_text()))?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Self(None));
        }
        serde_json::from_slice::<Option<T>>(&bytes)
            .map(Self)
            .map_err(|e| AppError::new(StatusCode::BAD_REQUEST, "invalid_json", &e.to_string()))
    }
}
