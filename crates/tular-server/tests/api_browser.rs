mod api_common;
use api_common::*;
use axum::http::{Method, StatusCode, header};
use serde_json::json;
use tular_core::Plan;

#[tokio::test]
async fn config_quote_and_slots_with_pk() {
    let e = env(Plan::Pro).await;
    let promo = e.early_bird(10).await;

    let r = e.get("/v1/config", &e.pk).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["site"]["slug"], e.site.slug);
    assert_eq!(r.body["site"]["currency"], "IDR");
    assert_eq!(r.body["cookie_days"], 30);
    assert!(r.body["program"].is_null());

    let r = e
        .post(
            "/v1/quote",
            &e.pk,
            json!({"items": [{"name": "Kelas", "unit_price": 499000}]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["subtotal"], 499000);
    assert_eq!(r.body["total"], 199000);
    assert!(r.body["quote_id"].is_null());

    let r = e.get(&format!("/v1/promos/{promo}/slots"), &e.pk).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["slots_total"], 10);
    assert_eq!(r.body["remaining"], 10);
}

#[tokio::test]
async fn pk_cannot_reserve_or_write() {
    let e = env(Plan::Pro).await;
    let r = e
        .post(
            "/v1/quote",
            &e.pk,
            json!({"subtotal": 100000, "reserve": true, "checkout_ref": "c1"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "reserve_requires_secret_key");

    // sk may reserve
    let r = e
        .post(
            "/v1/quote",
            &e.sk,
            json!({"subtotal": 100000, "reserve": true, "checkout_ref": "c1"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["quote_id"].as_str().unwrap().starts_with("quo_"));

    // pk on secret endpoints
    for (m, p) in [
        (Method::GET, "/v1/promos"),
        (Method::POST, "/v1/promos"),
        (Method::POST, "/v1/products"),
        (Method::POST, "/v1/conversions"),
        (Method::GET, "/v1/affiliates"),
        (Method::PUT, "/v1/program"),
        (Method::GET, "/v1/stats"),
    ] {
        let r = call(&e.app, m.clone(), p, Some(&e.pk), &[], Some(json!({}))).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{m} {p}");
        assert_eq!(r.code(), "secret_key_required");
    }
}

#[tokio::test]
async fn missing_and_bad_keys_are_401() {
    let e = env(Plan::Pro).await;
    let r = call(&e.app, Method::GET, "/v1/config", None, &[], None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.code(), "unauthorized");
    let r = e.get("/v1/promos", "tular_sk_nope").await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn click_tracking_and_share_kit() {
    let e = env(Plan::Pro).await;
    e.put("/v1/program", &e.sk, json!({})).await;
    let r = e
        .post(
            "/v1/affiliates",
            &e.sk,
            json!({"name": "Andi", "email": "andi@x.test"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let code = r.body["affiliate"]["code"].as_str().unwrap().to_string();
    let aff_id = r.body["affiliate"]["id"].as_str().unwrap().to_string();

    let r = e
        .post(
            "/v1/track/click",
            &e.pk,
            json!({"ref": code, "referer": "https://x.test/"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    // second click the same day is deduplicated, unknown code is ignored: both 204
    let r = e.post("/v1/track/click", &e.pk, json!({"ref": code})).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = e
        .post("/v1/track/click", &e.pk, json!({"ref": "NOPE123"}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    let r = e.get(&format!("/v1/affiliates/{aff_id}"), &e.sk).await;
    assert_eq!(r.body["stats"]["clicks"], 1);

    // share token comes from the DB (the API only returns the kit by token)
    let token: String = sqlx::query_scalar("SELECT share_token FROM affiliates WHERE id = ?")
        .bind(&aff_id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    let r = e.get(&format!("/v1/share-kit?token={token}"), &e.pk).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["code"], code);
    assert!(
        r.body["wa_url"]
            .as_str()
            .unwrap()
            .starts_with("https://wa.me/")
    );

    let r = e.get("/v1/share-kit?token=nope", &e.pk).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = e.get("/v1/share-kit", &e.pk).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "invalid_query");
}

#[tokio::test]
async fn cors_for_pk_endpoints_only() {
    let e = env(Plan::Pro).await;
    // preflight needs no key
    let r = call(
        &e.app,
        Method::OPTIONS,
        "/v1/quote",
        None,
        &[
            ("origin", "https://shop.example.com"),
            ("access-control-request-method", "POST"),
        ],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        r.headers[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://shop.example.com"
    );
    assert!(
        r.headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
            .to_str()
            .unwrap()
            .contains("Authorization")
    );

    // empty allowed_origins = any origin
    let r = call(
        &e.app,
        Method::GET,
        "/v1/config",
        Some(&e.pk),
        &[("origin", "https://anywhere.test")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.headers[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://anywhere.test"
    );

    // restrict origins
    let r = e
        .patch(
            &format!("/v1/sites/{}", e.site.id),
            &e.ak,
            json!({"allowed_origins": ["https://shop.example.com"]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let r = call(
        &e.app,
        Method::GET,
        "/v1/config",
        Some(&e.pk),
        &[("origin", "https://shop.example.com")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    let r = call(
        &e.app,
        Method::GET,
        "/v1/config",
        Some(&e.pk),
        &[("origin", "https://evil.test")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "origin_not_allowed");
    assert!(!r.headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));

    // a secret key must not be used from a browser
    let r = call(
        &e.app,
        Method::GET,
        "/v1/config",
        Some(&e.sk),
        &[("origin", "https://shop.example.com")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "secret_key_in_browser");

    // secret endpoints send no CORS headers, even with an Origin
    let r = call(
        &e.app,
        Method::GET,
        "/v1/promos",
        Some(&e.sk),
        &[("origin", "https://shop.example.com")],
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(!r.headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    let r = call(
        &e.app,
        Method::OPTIONS,
        "/v1/promos",
        None,
        &[("origin", "https://shop.example.com")],
        None,
    )
    .await;
    assert!(!r.headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
}

/// Affiliate links move to the site's own domain when the widget shows up on the landing page.
#[tokio::test]
async fn widget_on_landing_switches_links_to_own_domain() {
    let e = env(Plan::Pro).await;
    let site = e.site.url.trim_end_matches('/').to_string();
    let r = e
        .put("/v1/program", &e.sk, json!({"status": "active"}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["link_mode"], "auto");
    let r = e
        .post(
            "/v1/affiliates",
            &e.sk,
            json!({"name": "Rina", "email": "rina@x.dev", "code": "RINA"}),
        )
        .await;
    assert!(r.status.is_success(), "{:?}", r.body);
    let id = r.body["id"]
        .as_str()
        .or(r.body["affiliate"]["id"].as_str())
        .unwrap()
        .to_string();
    let path = format!("/v1/affiliates/{id}");
    let tular = format!("http://localhost:8080/r/{}/RINA", e.site.slug);
    let own = format!("{site}/?ref=RINA");
    let link = async || e.get(&path, &e.sk).await.body["link"].clone();
    let ping = async |key: &str, origin: &str, page: &str| {
        let uri = format!("/v1/config?page={page}");
        let r = call(
            &e.app,
            Method::GET,
            &uri,
            Some(key),
            &[("origin", origin)],
            None,
        )
        .await;
        r.status
    };
    assert_eq!(link().await, tular);

    // Another page, another host, a page that does not match the Origin: no switch.
    ping(&e.pk, &site, &format!("{site}/checkout")).await;
    ping(&e.pk, "https://evil.test", "https://evil.test/").await;
    ping(&e.pk, "https://evil.test", &format!("{site}/")).await;
    ping(&e.pk, &site, "not-a-url").await;
    assert_eq!(link().await, tular);

    assert_eq!(
        ping(&e.pk, &site, &format!("{site}/")).await,
        StatusCode::OK
    );
    assert_eq!(link().await, own);
    let list = e.get("/v1/affiliates", &e.sk).await;
    assert_eq!(list.body["data"][0]["link"], own);

    // New landing page without the widget: back to the redirect, unless the owner forces it.
    let landing = format!("{site}/promo?utm=ig");
    e.put("/v1/program", &e.sk, json!({"landing_url": landing}))
        .await;
    assert_eq!(link().await, tular);
    e.put("/v1/program", &e.sk, json!({"link_mode": "direct"}))
        .await;
    assert_eq!(link().await, format!("{site}/promo?utm=ig&ref=RINA"));
    e.put(
        "/v1/program",
        &e.sk,
        json!({"landing_url": null, "link_mode": "tular"}),
    )
    .await;
    assert_eq!(link().await, tular);
}
