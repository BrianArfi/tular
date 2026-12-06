mod api_common;
use api_common::*;
use axum::{
    Router,
    http::{Method, StatusCode, header},
    middleware,
};
use serde_json::json;
use std::sync::Arc;
use tular_core::{Plan, mail::MemoryMailer};
use tular_server::{AppState, api, ratelimit};

#[tokio::test]
async fn me_sites_and_keys() {
    let e = env(Plan::Pro).await;
    let r = e.get("/v1/me", &e.ak).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["plan"], "pro");
    assert_eq!(r.body["key_kind"], "ak");
    assert_eq!(r.body["limits"]["sites"], 5);
    assert_eq!(r.body["sites"].as_array().unwrap().len(), 1);
    let r = e.get("/v1/me", &e.sk).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["key_kind"], "sk");

    let r = e
        .post(
            "/v1/sites",
            &e.ak,
            json!({"name": "Toko Dua", "url": "https://dua.example.com"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["slug"], "toko-dua");
    let r = e.get("/v1/sites", &e.ak).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 2);

    // sk cannot use account endpoints
    let r = e.get("/v1/sites", &e.sk).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "account_key_required");
    let r = e
        .post(
            "/v1/sites",
            &e.sk,
            json!({"name": "x", "url": "https://x.test"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // keys
    let r = e
        .post(
            "/v1/sites/toko-dua/keys",
            &e.ak,
            json!({"kind": "sk", "name": "server"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let raw = r.body["raw"].as_str().unwrap().to_string();
    assert!(raw.starts_with("tular_sk_"));
    let key_id = r.body["key"]["id"].as_str().unwrap().to_string();
    let r = e.get("/v1/promos", &raw).await;
    assert_eq!(r.status, StatusCode::OK);
    let r = e.get("/v1/sites/toko-dua/keys", &e.ak).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert!(r.body["data"][0].get("raw").is_none());
    let r = e
        .post("/v1/sites/toko-dua/keys", &e.ak, json!({"kind": "ak"}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = e.delete(&format!("/v1/keys/{key_id}"), &e.ak).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = e.get("/v1/promos", &raw).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn account_key_needs_site_selection() {
    let e = env(Plan::Pro).await;
    let r = e.get("/v1/promos", &e.ak).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "site_required");

    let r = e.ak_get("/v1/promos").await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let r = e
        .get(&format!("/v1/promos?site={}", e.site.id), &e.ak)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = e.get("/v1/promos?site=does-not-exist", &e.ak).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // a site of another account is not reachable with this account key
    let (other, _) = e.other_tenant().await;
    let r = e
        .get(&format!("/v1/promos?site={}", other.slug), &e.ak)
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn secret_key_of_site_a_cannot_touch_site_b() {
    let e = env(Plan::Pro).await;
    let (_, sk_b) = e.other_tenant().await;
    let promo_a = e.early_bird(3).await;

    let r = e.get(&format!("/v1/promos/{promo_a}"), &sk_b).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = e
        .patch(
            &format!("/v1/promos/{promo_a}"),
            &sk_b,
            json!({"status": "paused"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = e.get(&format!("/v1/promos/{promo_a}/stats"), &sk_b).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = e.get("/v1/promos", &sk_b).await;
    assert!(r.body["data"].as_array().unwrap().is_empty());

    let aff = e
        .post(
            "/v1/affiliates",
            &e.sk,
            json!({"name": "Andi", "email": "a@x.test"}),
        )
        .await;
    let aff_id = aff.body["affiliate"]["id"].as_str().unwrap();
    let r = e.get(&format!("/v1/affiliates/{aff_id}"), &sk_b).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = e
        .post(
            &format!("/v1/affiliates/{aff_id}/rotate-portal-link"),
            &sk_b,
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // a site-b site selector on a site-a sk key is ignored: the key's own site wins
    let r = e
        .get(&format!("/v1/promos?site={}", e.site.slug), &sk_b)
        .await;
    assert!(r.body["data"].as_array().unwrap().is_empty());
    // site b's key cannot rewrite site a's site settings through the account endpoints
    let r = e
        .patch(
            &format!("/v1/sites/{}", e.site.id),
            &sk_b,
            json!({"name": "pwned"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn signup_returns_202_and_sends_a_magic_link() {
    let e = env(Plan::Pro).await;
    let r = call(
        &e.app,
        Method::POST,
        "/v1/signup",
        None,
        &[],
        Some(json!({"email": "Baru@Example.com", "name": "Baru", "wa": "0812345678"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    assert_eq!(r.body["status"], "accepted");
    let mails = e.mailer.take();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "baru@example.com");
    assert!(mails[0].text.contains("/auth/verify?t="));
    let (name, wa): (String, String) =
        sqlx::query_as("SELECT name, wa FROM accounts WHERE email = 'baru@example.com'")
            .fetch_one(&e.db.read)
            .await
            .unwrap();
    assert_eq!(name, "Baru");
    assert_eq!(wa, "62812345678");

    // existing account: same answer, profile untouched
    let r = call(
        &e.app,
        Method::POST,
        "/v1/signup",
        None,
        &[],
        Some(json!({"email": "baru@example.com", "name": "Hacker"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let name: String =
        sqlx::query_scalar("SELECT name FROM accounts WHERE email = 'baru@example.com'")
            .fetch_one(&e.db.read)
            .await
            .unwrap();
    assert_eq!(name, "Baru");

    let r = call(
        &e.app,
        Method::POST,
        "/v1/signup",
        None,
        &[],
        Some(json!({"email": "not-an-email"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
}

#[tokio::test]
async fn rate_limit_returns_429_on_a_tight_config() {
    let e = env(Plan::Pro).await;
    let limits = Arc::new(ratelimit::RateLimits::with_quotas(false, 2, 2, 3));
    let app: Router = api::routes()
        .layer(middleware::from_fn_with_state(
            limits,
            ratelimit::middleware,
        ))
        .with_state(e.state.clone());
    let hit = |method: Method, path: &'static str, key: Option<String>, body| {
        let app = app.clone();
        async move { call(&app, method, path, key.as_deref(), &[], body).await }
    };
    // pk class: 2 per minute
    for _ in 0..2 {
        let r = hit(Method::GET, "/v1/config", Some(e.pk.clone()), None).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    let r = hit(Method::GET, "/v1/config", Some(e.pk.clone()), None).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(r.code(), "rate_limited");
    assert!(r.headers.contains_key(header::RETRY_AFTER));
    // signup (auth class: 2 per minute)
    for _ in 0..2 {
        let r = hit(
            Method::POST,
            "/v1/signup",
            None,
            Some(json!({"email": "x@y.test"})),
        )
        .await;
        assert_eq!(r.status, StatusCode::ACCEPTED);
    }
    let r = hit(
        Method::POST,
        "/v1/signup",
        None,
        Some(json!({"email": "x@y.test"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    // secret class: 3 per minute
    for _ in 0..3 {
        let r = hit(Method::GET, "/v1/promos", Some(e.sk.clone()), None).await;
        assert_eq!(r.status, StatusCode::OK);
    }
    let r = hit(Method::GET, "/v1/promos", Some(e.sk.clone()), None).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    let _: Option<MemoryMailer> = None;
    let _: Option<AppState> = None;
}

#[tokio::test]
async fn openapi_and_docs_pages() {
    let e = env(Plan::Pro).await;
    let r = call(&e.app, Method::GET, "/openapi.json", None, &[], None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["openapi"].as_str().unwrap()[..1].to_string(), "3");
    let paths = r.body["paths"].as_object().unwrap();
    for p in [
        "/v1/config",
        "/v1/quote",
        "/v1/promos",
        "/v1/promos/{id}/slots",
        "/v1/conversions",
        "/v1/signup",
        "/v1/sites/{id}/keys",
        "/v1/templates/{kind}/preview",
        "/v1/stats",
        "/v1/customers/{id}",
        "/v1/payouts/{id}/mark-paid",
    ] {
        assert!(paths.contains_key(p), "missing {p}");
    }
    let schemas = r.body["components"]["schemas"].as_object().unwrap();
    for s in [
        "QuoteInput",
        "QuoteResult",
        "Promo",
        "ConversionResult",
        "ErrorBody",
        "Affiliate",
    ] {
        assert!(schemas.contains_key(s), "missing schema {s}");
    }
    assert!(r.body["components"]["securitySchemes"]["bearer"].is_object());

    let req = axum::http::Request::builder()
        .uri("/docs/api")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = tower::ServiceExt::oneshot(e.app.clone(), req)
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let csp = res.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(csp.contains("script-src 'self' 'unsafe-inline'"));
    // other pages keep the strict policy
    let req = axum::http::Request::builder()
        .uri("/login")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = tower::ServiceExt::oneshot(e.app.clone(), req)
        .await
        .unwrap();
    let csp = res.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap();
    assert!(!csp.contains("unsafe-inline"));
}
