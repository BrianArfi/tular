//! Magic-link login, session cookie, CSRF (contract section 9).
use super::render;
use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{FromRequestParts, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use tular_core::{Account, Error, auth, crypto::constant_time_eq, mail::Email};

pub const COOKIE: &str = "tular_s";
const SESSION_MAX_AGE: u64 = 30 * 86_400;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login_submit))
        .route("/auth/verify", get(verify_page).post(verify_submit))
        .route("/logout", post(logout))
}

// ---------- cookies ----------

pub fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

fn session_cookie(raw: &str, secure: bool) -> String {
    format!(
        "{COOKIE}={raw}; Path=/; Max-Age={SESSION_MAX_AGE}; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    )
}

fn clear_cookie(secure: bool) -> String {
    format!(
        "{COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{}",
        if secure { "; Secure" } else { "" }
    )
}

fn with_cookie(mut res: Response, cookie: &str) -> AppResult<Response> {
    let v = HeaderValue::from_str(cookie)
        .map_err(|e| Error::Internal(anyhow::anyhow!("bad cookie value: {e}")))?;
    res.headers_mut().append(header::SET_COOKIE, v);
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

// ---------- extractors ----------

/// Logged-in dashboard user. Missing or expired session redirects to `/login`
/// (htmx requests get `HX-Redirect` instead).
#[derive(Debug, Clone)]
pub struct SessionUser {
    pub account: Account,
    pub csrf: String,
    /// Raw session id from the cookie.
    pub session_id: String,
}

impl SessionUser {
    /// Verify the CSRF token from the `X-CSRF-Token` header or the form's `_csrf` field
    /// (constant time). Call this first in every non-GET panel handler.
    pub fn check_csrf(&self, headers: &HeaderMap, form_field: Option<&str>) -> AppResult<()> {
        let submitted = headers
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .or(form_field)
            .unwrap_or("");
        if !submitted.is_empty() && constant_time_eq(submitted, &self.csrf) {
            Ok(())
        } else {
            Err(AppError::csrf())
        }
    }
}

fn login_redirect(headers: &HeaderMap) -> Response {
    if headers.contains_key("hx-request") {
        let mut res = StatusCode::UNAUTHORIZED.into_response();
        res.headers_mut()
            .insert("hx-redirect", HeaderValue::from_static("/login"));
        res
    } else {
        Redirect::to("/login").into_response()
    }
}

async fn load_session(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<SessionUser>, AppError> {
    let Some(raw) = cookie_value(headers, COOKIE) else {
        return Ok(None);
    };
    match auth::session(&state.db, raw).await {
        Ok((account, csrf)) => Ok(Some(SessionUser {
            account,
            csrf,
            session_id: raw.to_string(),
        })),
        Err(Error::Unauthorized | Error::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl FromRequestParts<AppState> for SessionUser {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        match load_session(state, &parts.headers).await {
            Ok(Some(u)) => Ok(u),
            Ok(None) => Err(login_redirect(&parts.headers)),
            Err(e) => Err(e.into_response()),
        }
    }
}

/// Like [`SessionUser`] but never rejects; for pages that behave differently when logged in.
pub struct MaybeSession(pub Option<SessionUser>);

impl FromRequestParts<AppState> for MaybeSession {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        load_session(state, &parts.headers)
            .await
            .map(Self)
            .map_err(IntoResponse::into_response)
    }
}

// ---------- templates ----------

#[derive(Template)]
#[template(path = "auth/login.html")]
struct LoginPage {
    csrf: Option<String>,
}

#[derive(Template)]
#[template(path = "auth/check_email.html")]
struct CheckEmailPage {
    csrf: Option<String>,
}

// ---------- handlers ----------

async fn login_page(MaybeSession(user): MaybeSession) -> AppResult<Response> {
    if user.is_some() {
        return Ok(Redirect::to("/panel").into_response());
    }
    Ok(render(LoginPage { csrf: None })?.into_response())
}

#[derive(Deserialize)]
struct LoginForm {
    email: String,
}

/// Mail a magic link, unless the address already got [`auth::LOGIN_THROTTLE_MAX`] links in the
/// last 15 minutes (then nothing is sent). Callers show the same answer either way.
pub async fn send_login_mail(state: &AppState, email: &str) {
    match auth::create_login_token_throttled(&state.db, email).await {
        Ok(Some(raw)) => {
            let link = format!("{}/auth/verify?t={raw}", state.cfg.base_url);
            let mail = Email {
                to: email.trim().to_string(),
                subject: "Link masuk Tular kamu".to_string(),
                text: format!(
                    "Halo,

Klik link ini buat masuk ke Tular:
{link}

Link berlaku 15 menit dan cuma bisa dipakai sekali. Kalau bukan kamu yang minta, abaikan saja email ini.

Tim Tular
"
                ),
            };
            if let Err(e) = state.mailer.send(mail).await {
                tracing::error!("login mail failed: {e}");
            }
        }
        Ok(None) => tracing::warn!("login mail throttled for one address"),
        // Invalid address: same answer as success, nothing sent.
        Err(Error::Validation { .. }) => {}
        Err(e) => tracing::error!("create_login_token failed: {e}"),
    }
}

/// Always answers "cek email" so the form cannot be used to probe which emails exist.
async fn login_submit(
    State(state): State<AppState>,
    Form(form): Form<LoginForm>,
) -> AppResult<Response> {
    send_login_mail(&state, &form.email).await;
    let res = render(CheckEmailPage { csrf: None })?.into_response();
    with_no_store(res)
}

fn with_no_store(mut res: Response) -> AppResult<Response> {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

#[derive(Deserialize)]
struct VerifyQuery {
    t: Option<String>,
}

#[derive(Deserialize)]
struct VerifyForm {
    t: Option<String>,
}

#[derive(Template)]
#[template(path = "auth/verify.html")]
struct VerifyPage {
    csrf: Option<String>,
    token: String,
}

#[derive(Template)]
#[template(path = "auth/verify_expired.html")]
struct VerifyExpiredPage {
    csrf: Option<String>,
}

fn expired_page() -> AppResult<Response> {
    let mut res = render(VerifyExpiredPage { csrf: None })?.into_response();
    *res.status_mut() = StatusCode::BAD_REQUEST;
    with_no_store(res)
}

/// GET only shows a confirm button and never consumes the token, so mail scanners that
/// prefetch links cannot burn it. The button POSTs the token to the same path.
async fn verify_page(
    State(state): State<AppState>,
    Query(q): Query<VerifyQuery>,
) -> AppResult<Response> {
    let token = q.t.unwrap_or_default();
    let token = token.trim();
    if token.is_empty() || !auth::peek_login_token(&state.db, token).await? {
        return expired_page();
    }
    let res = render(VerifyPage {
        csrf: None,
        token: token.to_string(),
    })?
    .into_response();
    with_no_store(res)
}

async fn verify_submit(
    State(state): State<AppState>,
    Form(form): Form<VerifyForm>,
) -> AppResult<Response> {
    let token = form.t.unwrap_or_default();
    if token.trim().is_empty() {
        return expired_page();
    }
    let account = match auth::consume_login_token(&state.db, &token, &state.cfg.admin_emails).await
    {
        Ok(a) => a,
        Err(Error::Unauthorized) => return expired_page(),
        Err(e) => return Err(e.into()),
    };
    let (raw, _csrf) = auth::create_session(&state.db, &account.id).await?;
    let to = if account.onboarded {
        "/panel"
    } else {
        "/onboarding"
    };
    let mut res = Redirect::to(to).into_response();
    res = with_cookie(res, &session_cookie(&raw, state.cfg.is_https()))?;
    Ok(res)
}

async fn logout(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> AppResult<Response> {
    let field = url::form_urlencoded::parse(&body)
        .find(|(k, _)| k == "_csrf")
        .map(|(_, v)| v.into_owned());
    user.check_csrf(&headers, field.as_deref())?;
    auth::delete_session(&state.db, &user.session_id).await?;
    with_cookie(
        Redirect::to("/login").into_response(),
        &clear_cookie(state.cfg.is_https()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; tular_s=abc; b=2".parse().unwrap());
        assert_eq!(cookie_value(&h, COOKIE), Some("abc"));
        assert_eq!(cookie_value(&h, "zzz"), None);
    }

    #[test]
    fn cookie_flags() {
        let c = session_cookie("x", true);
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Lax") && c.contains("Secure"));
        assert!(!session_cookie("x", false).contains("Secure"));
    }
}
