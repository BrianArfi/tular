use crate::{api, app::AppState, assets, error, mcp, ratelimit, security, web};
use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::{StatusCode, header},
    middleware,
    routing::get,
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use tower_http::{
    compression::CompressionLayer,
    limit::RequestBodyLimitLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

pub const BODY_LIMIT: usize = 64 * 1024;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

async fn healthz() -> Json<serde_json::Value> {
    Json(json!({"ok": true, "version": env!("CARGO_PKG_VERSION")}))
}

async fn not_found() -> error::AppError {
    error::AppError::from(tular_core::Error::NotFound)
}

/// Merge every module router and wrap it in the shared layers.
pub fn build(state: AppState) -> Router {
    let limits = Arc::new(ratelimit::RateLimits::new(state.cfg.trust_proxy));
    let sec = security::SecurityCfg {
        hsts: state.cfg.is_https(),
    };
    Router::new()
        .route("/healthz", get(healthz))
        .merge(api::routes())
        .merge(mcp::routes(&state.cfg))
        .merge(web::public::routes())
        .merge(web::demo::routes())
        .merge(web::auth::routes())
        .merge(web::panel::routes())
        .merge(web::portal::routes())
        .merge(web::admin::routes())
        .merge(assets::routes())
        .fallback(not_found)
        // innermost first
        .layer(middleware::from_fn_with_state(
            limits,
            ratelimit::middleware,
        ))
        .layer(middleware::from_fn(error::html_errors))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(RequestBodyLimitLayer::new(BODY_LIMIT))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn_with_state(sec, security::middleware))
        .layer(TraceLayer::new_for_http())
        .layer(PropagateRequestIdLayer::new(
            header::HeaderName::from_static("x-request-id"),
        ))
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .with_state(state)
}
