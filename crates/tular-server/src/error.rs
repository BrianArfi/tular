//! `tular_core::Error` to HTTP. API paths (`/v1`, `/mcp`, `/openapi.json`) get the JSON body from
//! contract section 7; every other path gets a friendly Indonesian HTML page (rendered by the
//! `html_errors` middleware, so handlers just return `Result<_, AppError>`).
use askama::Template;
use axum::{
    Json,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use serde_json::json;
use tular_core::Error;

#[derive(Debug, Clone)]
pub struct AppError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub field: Option<String>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    /// Explicit status and code, for cases the core error enum has no room for
    /// (for example `forbidden` with code `reserve_requires_secret_key`).
    pub fn new(status: StatusCode, code: &str, message: &str) -> Self {
        Self {
            status,
            code: code.to_string(),
            message: message.to_string(),
            field: None,
        }
    }

    pub fn csrf() -> Self {
        Self::new(StatusCode::FORBIDDEN, "csrf_invalid", "invalid CSRF token")
    }
}

impl From<Error> for AppError {
    fn from(e: Error) -> Self {
        let (status, code, message, field) = match &e {
            Error::Validation {
                field,
                code,
                message,
            } => (
                StatusCode::BAD_REQUEST,
                code.clone(),
                message.clone(),
                field.clone(),
            ),
            Error::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized".into(),
                "missing or invalid credentials".into(),
                None,
            ),
            Error::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden".into(),
                "this credential cannot do that".into(),
                None,
            ),
            Error::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found".into(),
                "not found".into(),
                None,
            ),
            Error::Conflict(m) => (StatusCode::CONFLICT, "conflict".into(), m.clone(), None),
            Error::LimitExceeded { .. } => (
                StatusCode::PAYMENT_REQUIRED,
                "limit_exceeded".into(),
                e.to_string(),
                None,
            ),
            Error::RateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited".into(),
                "rate limited".into(),
                None,
            ),
            Error::Internal(inner) => {
                tracing::error!("internal error: {inner:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error".into(),
                    "internal error".into(),
                    None,
                )
            }
        };
        Self {
            status,
            code,
            message,
            field,
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        Error::from(e).into()
    }
}

impl From<askama::Error> for AppError {
    fn from(e: askama::Error) -> Self {
        Error::Internal(anyhow::Error::new(e)).into()
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body =
            json!({"error": {"code": self.code, "message": self.message, "field": self.field}});
        let mut res = (self.status, Json(body)).into_response();
        if self.status == StatusCode::TOO_MANY_REQUESTS {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        res.extensions_mut().insert(self);
        res
    }
}

fn is_api_path(path: &str) -> bool {
    path == "/v1"
        || path.starts_with("/v1/")
        || path == "/mcp"
        || path.starts_with("/mcp/")
        || path == "/openapi.json"
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    csrf: Option<String>,
    status: u16,
    title: &'static str,
    message: &'static str,
    show_login: bool,
}

fn page_texts(status: StatusCode) -> (&'static str, &'static str) {
    match status.as_u16() {
        400 => (
            "Permintaan tidak valid",
            "Ada data yang belum pas. Cek lagi lalu coba ulang.",
        ),
        401 => (
            "Kamu perlu masuk dulu",
            "Link masuk tidak valid, sudah dipakai, atau sudah kedaluwarsa. Minta link baru ya.",
        ),
        402 => (
            "Batas paket tercapai",
            "Paket kamu sudah di batas ini. Upgrade dulu untuk lanjut.",
        ),
        403 => ("Akses ditolak", "Kamu tidak punya izin untuk membuka ini."),
        404 => (
            "Halaman tidak ketemu",
            "Alamat yang kamu buka tidak ada atau sudah dipindah.",
        ),
        409 => (
            "Data bentrok",
            "Data yang sama sudah ada. Segarkan halaman lalu coba lagi.",
        ),
        429 => (
            "Kebanyakan permintaan",
            "Pelan-pelan dulu. Coba lagi sebentar lagi.",
        ),
        _ => (
            "Ada yang salah di sisi kami",
            "Kami sudah mencatat masalahnya. Coba lagi sebentar lagi.",
        ),
    }
}

/// Replaces the JSON error body with an HTML page on non-API paths.
pub async fn html_errors(req: Request, next: Next) -> Response {
    let api = is_api_path(req.uri().path());
    let res = next.run(req).await;
    if api {
        return res;
    }
    let Some(err) = res.extensions().get::<AppError>().cloned() else {
        return res;
    };
    let (title, message) = page_texts(err.status);
    let page = ErrorPage {
        csrf: None,
        status: err.status.as_u16(),
        title,
        message,
        show_login: err.status == StatusCode::UNAUTHORIZED,
    };
    match page.render() {
        Ok(html) => {
            let mut out = (err.status, Html(html)).into_response();
            if let Some(v) = res.headers().get(header::RETRY_AFTER) {
                out.headers_mut().insert(header::RETRY_AFTER, v.clone());
            }
            out
        }
        Err(e) => {
            tracing::error!("error page render failed: {e}");
            (err.status, title).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_map() {
        let cases: Vec<(Error, u16, &str)> = vec![
            (Error::NotFound, 404, "not_found"),
            (Error::Unauthorized, 401, "unauthorized"),
            (Error::Forbidden, 403, "forbidden"),
            (Error::Conflict("x".into()), 409, "conflict"),
            (
                Error::LimitExceeded {
                    what: "sites".into(),
                    limit: 1,
                },
                402,
                "limit_exceeded",
            ),
            (Error::RateLimited, 429, "rate_limited"),
            (
                tular_core::invalid("f", "bad_thing", "nope"),
                400,
                "bad_thing",
            ),
        ];
        for (e, status, code) in cases {
            let a = AppError::from(e);
            assert_eq!(a.status.as_u16(), status);
            assert_eq!(a.code, code);
        }
    }

    #[test]
    fn internal_hides_details() {
        let a = AppError::from(Error::Internal(anyhow::anyhow!("secret detail")));
        assert_eq!(a.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(a.message, "internal error");
    }
}
