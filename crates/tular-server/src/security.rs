//! Security headers (contract section 7). Added to HTML responses; a handler that already set
//! its own `Content-Security-Policy` (for example `/docs/api`, Scalar needs a relaxed one) keeps it.
use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, header},
    middleware::Next,
    response::Response,
};

pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

#[derive(Clone, Copy)]
pub struct SecurityCfg {
    pub hsts: bool,
}

fn put(h: &mut HeaderMap, name: HeaderName, v: &'static str) {
    if !h.contains_key(&name) {
        h.insert(name, HeaderValue::from_static(v));
    }
}

pub async fn middleware(State(cfg): State<SecurityCfg>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    let h = res.headers_mut();
    put(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    if !is_html {
        return res;
    }
    put(h, header::CONTENT_SECURITY_POLICY, CSP);
    let private = path.starts_with("/a/") || path.starts_with("/auth/");
    put(
        h,
        header::REFERRER_POLICY,
        if private {
            "no-referrer"
        } else {
            "strict-origin-when-cross-origin"
        },
    );
    put(
        h,
        HeaderName::from_static("permissions-policy"),
        "camera=(), microphone=(), geolocation=()",
    );
    if cfg.hsts {
        put(h, header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    res
}
