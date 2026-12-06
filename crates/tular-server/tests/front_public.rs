//! Public pages: landing, docs, legal, llms files, widget and demo shop.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode, header},
};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    mail::MemoryMailer,
    testing::{test_config, test_db},
};
use tular_server::{AppState, router};

async fn app_with_contact(contact: &str) -> (Router, tempfile::TempDir) {
    let (db, dir) = test_db().await;
    let mut cfg = test_config();
    cfg.contact = contact.to_string();
    let secrets = Arc::new(cfg.secrets().unwrap());
    let state = AppState::new(db, Arc::new(cfg), secrets, Arc::new(MemoryMailer::new())).unwrap();
    (router::build(state), dir)
}

async fn get(app: &Router, uri: &str) -> (Response<Body>, String) {
    let res = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = res.into_parts();
    let text = String::from_utf8(to_bytes(body, usize::MAX).await.unwrap().to_vec()).unwrap();
    (Response::from_parts(parts, Body::empty()), text)
}

#[tokio::test]
async fn landing_has_story_cta_and_pricing() {
    let (app, _d) = app_with_contact("halo@example.com").await;
    let (res, html) = get(&app, "/").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(html.contains("Mulai gratis"));
    assert!(html.contains("https://github.com/BrianArfi/tular"));
    assert!(html.contains("Rp19.000"));
    assert!(html.contains("Rp49.000"));
    assert!(html.contains("claude mcp add --transport http tular https://tular.brianarfi.com/mcp"));
    assert!(!html.contains('\u{2014}') && !html.contains('\u{2013}'));
    assert!(!html.contains(" style=\""), "inline styles break the CSP");
    assert!(!html.contains("<script>"), "inline scripts break the CSP");
}

#[tokio::test]
async fn legal_pages_show_contact_from_config() {
    let (app, _d) = app_with_contact("halo@example.com").await;
    for path in ["/privacy", "/terms"] {
        let (res, html) = get(&app, path).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(html.contains("halo@example.com"), "{path}");
        assert!(
            !html.contains('\u{2014}') && !html.contains('\u{2013}'),
            "{path}"
        );
    }
    let (_, privacy) = get(&app, "/privacy").await;
    assert!(privacy.contains("UU PDP") || privacy.contains("27 Tahun 2022"));
    assert!(privacy.contains("hash"));
    let (_, terms) = get(&app, "/terms").await;
    assert!(terms.contains("AGPL-3.0"));
    assert!(terms.contains("2 lapis"));
}

#[tokio::test]
async fn docs_render_markdown() {
    let (app, _d) = app_with_contact("").await;
    let (res, html) = get(&app, "/docs").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(html.contains("<h1>Panduan integrasi Tular</h1>"));
    assert!(html.contains("<table>"));
    let (res, html) = get(&app, "/docs/mcp").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(html.contains("record_conversion"));
}

#[tokio::test]
async fn llms_files_are_plain_text() {
    let (app, _d) = app_with_contact("").await;
    let (res, short) = get(&app, "/llms.txt").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(short.starts_with("# Tular"));
    let (_, full) = get(&app, "/llms-full.txt").await;
    assert!(full.contains("/v1/quote"));
    assert!(full.contains("record_conversion"));
}

#[tokio::test]
async fn widget_is_served_with_cors_and_cache() {
    let (app, _d) = app_with_contact("").await;
    let (res, js) = get(&app, "/w.js").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(res.headers()[header::CACHE_CONTROL], "public, max-age=3600");
    assert!(js.contains("window.Tular"));
    assert!(js.contains("data-tular-code-box"));
}

#[tokio::test]
async fn demo_shop_is_served() {
    let (app, _d) = app_with_contact("").await;
    for path in [
        "/demo",
        "/demo/thank-you",
        "/demo/demo.css",
        "/demo/demo.js",
    ] {
        let (res, body) = get(&app, path).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(!body.is_empty(), "{path}");
    }
    let (_, html) = get(&app, "/demo").await;
    assert!(html.contains("Rp499.000"));
    assert!(html.contains("data-tular-code-box"));
    assert!(!html.contains("<script>"));
}
