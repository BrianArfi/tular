mod api_common;
use api_common::*;
use axum::http::StatusCode;
use serde_json::json;
use tular_core::Plan;

#[tokio::test]
async fn products_crud() {
    let e = env(Plan::Pro).await;
    let r = e
        .post(
            "/v1/products",
            &e.sk,
            json!({"sku": "kelas", "name": "Kelas AI", "price": 499000}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let id = r.body["id"].as_str().unwrap().to_string();
    assert_eq!(r.body["price"], 499000);

    // upsert by sku keeps the id
    let r = e
        .post(
            "/v1/products",
            &e.sk,
            json!({"sku": "kelas", "name": "Kelas AI v2", "price": 450000}),
        )
        .await;
    assert_eq!(r.body["id"], id);

    let r = e
        .patch(
            &format!("/v1/products/{id}"),
            &e.sk,
            json!({"price": 399000, "active": false}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["price"], 399000);
    assert_eq!(r.body["active"], false);
    assert_eq!(r.body["name"], "Kelas AI v2");

    let r = e.get("/v1/products", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert!(r.body["next_cursor"].is_null());

    let r = e
        .patch("/v1/products/prd_nope", &e.sk, json!({"price": 1}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let r = e.delete(&format!("/v1/products/{id}"), &e.sk).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = e.get("/v1/products", &e.sk).await;
    assert!(r.body["data"].as_array().unwrap().is_empty());

    // a bad body is a 400 with the error envelope
    let r = e.post("/v1/products", &e.sk, json!({"sku": "x"})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "invalid_json");
}

#[tokio::test]
async fn promos_and_codes() {
    let e = env(Plan::Pro).await;
    let id = e.early_bird(5).await;

    let r = e
        .post(
            "/v1/promos",
            &e.sk,
            json!({"name": "Komunitas", "kind": "code", "discount_type": "percent", "value": 1000, "code": "KOMUNITAS"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["codes"][0], "KOMUNITAS");
    let code_promo = r.body["id"].as_str().unwrap().to_string();

    let r = e.get("/v1/promos", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 2);
    let r = e.get("/v1/promos?status=paused", &e.sk).await;
    assert!(r.body["data"].as_array().unwrap().is_empty());
    let r = e.get("/v1/promos?limit=1", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    let cursor = r.body["next_cursor"].as_str().unwrap().to_string();
    let r = e
        .get(&format!("/v1/promos?limit=1&cursor={cursor}"), &e.sk)
        .await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert!(r.body["next_cursor"].is_null());

    let r = e
        .patch(
            &format!("/v1/promos/{id}"),
            &e.sk,
            json!({"status": "paused"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["status"], "paused");
    let r = e.get(&format!("/v1/promos/{id}"), &e.sk).await;
    assert_eq!(r.body["slots_total"], 5);
    let r = e.get(&format!("/v1/promos/{id}/stats"), &e.sk).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["uses"], 0);

    // codes
    let r = e
        .post(
            "/v1/codes",
            &e.sk,
            json!({"promo_id": code_promo, "code": "extra10", "max_uses": 3}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["data"][0]["code"], "EXTRA10");
    let cid = r.body["data"][0]["id"].as_str().unwrap().to_string();
    let r = e
        .get(&format!("/v1/codes?promo_id={code_promo}"), &e.sk)
        .await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 2);
    let r = e
        .patch(
            &format!("/v1/codes/{cid}"),
            &e.sk,
            json!({"status": "disabled"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["status"], "disabled");

    // bulk codes
    let r = e
        .post(
            "/v1/codes",
            &e.sk,
            json!({"promo_id": code_promo, "count": 5, "prefix": "VIP"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["data"].as_array().unwrap().len(), 5);
    assert!(
        r.body["data"][0]["code"]
            .as_str()
            .unwrap()
            .starts_with("VIP")
    );

    // a quote with the code
    let r = e
        .post(
            "/v1/quote",
            &e.pk,
            json!({"subtotal": 100000, "code": "komunitas"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["total"], 90000);
}

#[tokio::test]
async fn free_plan_limits_map_to_402() {
    let e = env(Plan::Free).await;
    for i in 0..5 {
        let r = e
            .post(
                "/v1/promos",
                &e.sk,
                json!({"name": format!("p{i}"), "kind": "auto", "discount_type": "percent", "value": 100}),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    }
    let r = e
        .post(
            "/v1/promos",
            &e.sk,
            json!({"name": "p6", "kind": "auto", "discount_type": "percent", "value": 100}),
        )
        .await;
    assert_eq!(r.status, StatusCode::PAYMENT_REQUIRED);
    assert_eq!(r.code(), "limit_exceeded");
}

#[tokio::test]
async fn program_get_put() {
    let e = env(Plan::Pro).await;
    let r = e.get("/v1/program", &e.sk).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(r.code(), "program_not_configured");

    let r = e
        .put(
            "/v1/program",
            &e.sk,
            json!({"l1_value": 2500, "hold_days": 7}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["l1_value"], 2500);
    assert_eq!(r.body["hold_days"], 7);
    assert_eq!(r.body["l2_value"], 500);

    let r = e
        .put("/v1/program", &e.sk, json!({"l1_value": 20000}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);

    let r = e.get("/v1/program", &e.sk).await;
    assert_eq!(r.body["l1_value"], 2500);
    let r = e.get("/v1/config", &e.pk).await;
    assert_eq!(r.body["program"]["buyer_discount_value"], 1000);
}
