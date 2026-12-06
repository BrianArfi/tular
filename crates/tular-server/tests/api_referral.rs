mod api_common;
use api_common::*;
use axum::http::StatusCode;
use serde_json::{Value, json};
use tular_core::{Plan, time};
use tular_referral::{PayoutDetails, affiliates, payouts};

async fn new_affiliate(e: &Env, name: &str, email: &str) -> Value {
    let r = e
        .post(
            "/v1/affiliates",
            &e.sk,
            json!({"name": name, "email": email}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body
}

#[tokio::test]
async fn affiliate_endpoints() {
    let e = env(Plan::Pro).await;
    e.put("/v1/program", &e.sk, json!({})).await;
    let made = new_affiliate(&e, "Andi", "andi@x.test").await;
    let id = made["affiliate"]["id"].as_str().unwrap();
    assert!(
        made["portal_url"]
            .as_str()
            .unwrap()
            .starts_with("http://localhost:8080/a/")
    );
    assert!(
        made["affiliate"]["link"]
            .as_str()
            .unwrap()
            .starts_with("http://localhost:8080/r/")
    );

    let r = e
        .post(
            "/v1/affiliates",
            &e.sk,
            json!({"name": "Dup", "email": "andi@x.test"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "conflict");

    let r = e.get("/v1/affiliates?q=andi", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert!(
        r.body["data"][0]["link"]
            .as_str()
            .unwrap()
            .starts_with("http://")
    );

    let r = e
        .patch(
            &format!("/v1/affiliates/{id}"),
            &e.sk,
            json!({"name": "Andi B", "l1_value_override": 3000}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["name"], "Andi B");
    assert_eq!(r.body["l1_value_override"], 3000);

    let r = e
        .post(
            &format!("/v1/affiliates/{id}/rotate-portal-link"),
            &e.sk,
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_ne!(r.body["portal_url"], made["portal_url"]);

    let r = e
        .get(&format!("/v1/affiliates/{id}/referrals"), &e.sk)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body["data"].as_array().unwrap().is_empty());

    let r = e.get("/v1/affiliates/aff_nope", &e.sk).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn conversion_idempotency_refund_and_commissions() {
    let e = env(Plan::Pro).await;
    e.put(
        "/v1/program",
        &e.sk,
        json!({"l1_value": 2000, "l2_value": 500}),
    )
    .await;
    let made = new_affiliate(&e, "Andi", "andi@x.test").await;
    let code = made["affiliate"]["code"].as_str().unwrap().to_string();
    let aff_id = made["affiliate"]["id"].as_str().unwrap().to_string();

    let body = json!({
        "order_id": "ORD-1", "amount_paid": 1000000, "code": code,
        "customer": {"email": "budi@x.test", "name": "Budi"}, "product_name": "Kelas"
    });
    let r = e.post("/v1/conversions", &e.sk, body.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["created"], true);
    let conv_id = r.body["conversion"]["id"].as_str().unwrap().to_string();
    assert_eq!(r.body["commissions"][0]["amount"], 200000);
    assert!(
        r.body["portal_url"].as_str().is_some(),
        "buyer is auto enrolled"
    );

    // the same order again: 200, created=false, same id, no second commission
    let r2 = e.post("/v1/conversions", &e.sk, body).await;
    assert_eq!(r2.status, StatusCode::OK, "{:?}", r2.body);
    assert_eq!(r2.body["created"], false);
    assert_eq!(r2.body["conversion"]["id"], conv_id);
    let r = e
        .get("/v1/commissions?affiliate_id=".to_string().as_str(), &e.sk)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = e
        .get(&format!("/v1/commissions?affiliate_id={aff_id}"), &e.sk)
        .await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert_eq!(r.body["data"][0]["status"], "pending");

    let r = e.get("/v1/conversions", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    let r = e.get(&format!("/v1/conversions/{conv_id}"), &e.sk).await;
    assert_eq!(r.body["amount_paid"], 1000000);
    assert_eq!(r.body["source"], "api");

    // customer anonymization
    let cust = r.body["customer"]["id"].as_str().unwrap().to_string();
    let r = e.delete(&format!("/v1/customers/{cust}"), &e.sk).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = e.get(&format!("/v1/conversions/{conv_id}"), &e.sk).await;
    assert!(r.body["customer"]["email"].is_null());
    assert_eq!(r.body["customer"]["name"], "Dihapus");
    let r = e.delete("/v1/customers/cus_nope", &e.sk).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // refund
    let r = e
        .post(
            &format!("/v1/conversions/{conv_id}/refund"),
            &e.sk,
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["status"], "refunded");
    let r = e
        .post(
            &format!("/v1/conversions/{conv_id}/refund"),
            &e.sk,
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    let r = e.get("/v1/commissions?status=reversed", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn reserved_quote_flows_into_conversion() {
    let e = env(Plan::Pro).await;
    let promo = e.early_bird(1).await;
    let q = e
        .post(
            "/v1/quote",
            &e.sk,
            json!({"subtotal": 499000, "reserve": true, "checkout_ref": "chk-1", "customer": {"email": "a@x.test"}}),
        )
        .await;
    assert_eq!(q.status, StatusCode::OK, "{:?}", q.body);
    assert_eq!(q.body["total"], 199000);
    let quote_id = q.body["quote_id"].as_str().unwrap();

    // the slot is held: a second buyer no longer gets the price
    let q2 = e
        .post("/v1/quote", &e.pk, json!({"subtotal": 499000}))
        .await;
    assert_eq!(q2.body["total"], 499000);

    let r = e
        .post(
            "/v1/conversions",
            &e.sk,
            json!({"order_id": "O-1", "quote_id": quote_id, "amount_paid": 199000}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let r = e.get(&format!("/v1/promos/{promo}/slots"), &e.pk).await;
    assert_eq!(r.body["slots_used"], 1);
    assert_eq!(r.body["remaining"], 0);
}

#[tokio::test]
async fn payout_flow_templates_webhooks_stats() {
    let e = env(Plan::Pro).await;
    e.put("/v1/program", &e.sk, json!({"min_payout": 1000}))
        .await;
    let made = new_affiliate(&e, "Andi", "andi@x.test").await;
    let code = made["affiliate"]["code"].as_str().unwrap().to_string();
    let aff_id = made["affiliate"]["id"].as_str().unwrap().to_string();
    let r = e
        .post(
            "/v1/conversions",
            &e.sk,
            json!({"order_id": "P1", "amount_paid": 500000, "code": code, "customer": {"email": "c@x.test"}}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);

    // approve by hand (the worker does it after hold_days), then the affiliate requests a payout
    sqlx::query("UPDATE commissions SET status = 'approved' WHERE affiliate_id = ?")
        .bind(&aff_id)
        .execute(&e.db.write)
        .await
        .unwrap();
    affiliates::set_payout_details(
        &e.db,
        &e.state.secrets,
        &e.site.id,
        &aff_id,
        PayoutDetails {
            method: "bank".into(),
            provider: "BCA".into(),
            account_number: "1234567890".into(),
            account_name: "Andi".into(),
        },
    )
    .await
    .unwrap();
    let p = payouts::request(&e.db, &e.state.cfg, &e.state.secrets, &e.site.id, &aff_id)
        .await
        .unwrap();
    assert_eq!(p.amount, 100000);

    let r = e.get("/v1/payouts?status=requested", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    assert_eq!(r.body["data"][0]["destination"]["provider"], "BCA");
    let r = e
        .post(
            &format!("/v1/payouts/{}/mark-paid", p.id),
            &e.sk,
            json!({"note": "TRF-1"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["status"], "paid");
    assert_eq!(r.body["destination"]["account_number"], "1234567890");
    let r = e
        .post(&format!("/v1/payouts/{}/reject", p.id), &e.sk, json!({}))
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{:?}", r.body);

    // templates
    let r = e.get("/v1/templates", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 5);
    let r = e
        .put(
            "/v1/templates/share",
            &e.sk,
            json!({"body": "Halo {nama}, pakai {link}"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["is_default"], false);
    let r = e
        .post(
            "/v1/templates/share/preview",
            &e.sk,
            json!({"body": "Coba {kode}"}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["body"].as_str().unwrap().starts_with("Coba "));
    let r = e
        .post("/v1/templates/share/preview", &e.sk, json!(null))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let r = e.delete("/v1/templates/share", &e.sk).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["is_default"], true);
    let r = e.put("/v1/templates/bogus", &e.sk, json!({})).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "invalid_path");

    // webhooks (https to a public IP literal; no request is sent in this test)
    let r = e
        .post(
            "/v1/webhooks",
            &e.sk,
            json!({"url": "https://8.8.8.8/hook", "events": ["conversion.created"]}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert!(r.body["secret"].as_str().unwrap().starts_with("whsec_"));
    let wid = r.body["webhook"]["id"].as_str().unwrap().to_string();
    let r = e
        .post("/v1/webhooks", &e.sk, json!({"url": "http://8.8.8.8/hook"}))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = e
        .post(
            "/v1/webhooks",
            &e.sk,
            json!({"url": "https://127.0.0.1/hook"}),
        )
        .await;
    assert_eq!(
        r.status,
        StatusCode::BAD_REQUEST,
        "SSRF guard: {:?}",
        r.body
    );
    let r = e.get("/v1/webhooks", &e.sk).await;
    assert_eq!(r.body["data"].as_array().unwrap().len(), 1);
    let r = e.delete(&format!("/v1/webhooks/{wid}"), &e.sk).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // stats
    let r = e.get("/v1/stats", &e.sk).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["orders"], 1);
    assert_eq!(r.body["revenue"], 500000);
    let day = time::day_key(time::now());
    let r = e
        .get(&format!("/v1/stats?from={day}&to={day}"), &e.sk)
        .await;
    assert_eq!(r.body["orders"], 1);
    let r = e.get("/v1/stats?from=garbage", &e.sk).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "invalid_date");
}

/// Absent field = no change, JSON null = clear (double-option PATCH/PUT semantics).
#[tokio::test]
async fn null_clears_nullable_fields_and_absent_keeps_them() {
    let e = env(Plan::Pro).await;
    let r = e
        .put(
            "/v1/program",
            &e.sk,
            json!({"landing_url": "https://shop.example.com/promo", "buyer_discount_max": 25000}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["landing_url"], "https://shop.example.com/promo");
    assert_eq!(r.body["buyer_discount_max"], 25000);

    // field absent: unchanged
    let r = e.put("/v1/program", &e.sk, json!({"hold_days": 7})).await;
    assert_eq!(r.body["landing_url"], "https://shop.example.com/promo");
    assert_eq!(r.body["buyer_discount_max"], 25000);
    assert_eq!(r.body["hold_days"], 7);

    // null: cleared
    let r = e
        .put(
            "/v1/program",
            &e.sk,
            json!({"landing_url": null, "buyer_discount_max": null}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["landing_url"].is_null());
    assert!(r.body["buyer_discount_max"].is_null());
    assert_eq!(r.body["hold_days"], 7);
    let r = e.get("/v1/program", &e.sk).await;
    assert!(r.body["landing_url"].is_null());

    // affiliate overrides
    let made = new_affiliate(&e, "Andi", "andi@mail.dev").await;
    let id = made["affiliate"]["id"].as_str().unwrap().to_string();
    let path = format!("/v1/affiliates/{id}");
    let r = e
        .patch(
            &path,
            &e.sk,
            json!({"l1_value_override": 3000, "l2_value_override": 700}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["l1_value_override"], 3000);
    // absent: unchanged
    let r = e.patch(&path, &e.sk, json!({"name": "Andi B"})).await;
    assert_eq!(r.body["l1_value_override"], 3000);
    assert_eq!(r.body["l2_value_override"], 700);
    // null clears only that one
    let r = e
        .patch(&path, &e.sk, json!({"l1_value_override": null}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["l1_value_override"].is_null());
    assert_eq!(r.body["l2_value_override"], 700);
    let r = e.get(&path, &e.sk).await;
    assert!(r.body["l1_value_override"].is_null());
    assert_eq!(r.body["l2_value_override"], 700);
}

#[tokio::test]
async fn null_clears_promo_limits() {
    let e = env(Plan::Pro).await;
    let r = e
        .post(
            "/v1/promos",
            &e.sk,
            json!({"name":"Early","kind":"auto","discount_type":"percent","value":1000,
                   "max_discount": 50000, "slots_total": 10}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let path = format!("/v1/promos/{}", r.body["id"].as_str().unwrap());
    let r = e.patch(&path, &e.sk, json!({"name": "Early 2"})).await;
    assert_eq!(r.body["slots_total"], 10);
    let r = e
        .patch(
            &path,
            &e.sk,
            json!({"slots_total": null, "max_discount": null}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["slots_total"].is_null());
    assert!(r.body["max_discount"].is_null());
}
