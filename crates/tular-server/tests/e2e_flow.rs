//! Full Definition-of-Done scenario over HTTP against the real router (hosted mode, MemoryMailer).
mod web_common;
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    KeyKind, Plan, accounts, auth,
    mail::MemoryMailer,
    testing::{test_config, test_db},
    time,
};
use tular_referral::commissions;
use tular_server::{AppState, router};
use web_common::{body, csrf_in, location};

struct World {
    app: axum::Router,
    state: AppState,
}

impl World {
    async fn json(
        &self,
        method: Method,
        path: &str,
        key: &str,
        extra: &[(&str, &str)],
        b: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut r = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {key}"));
        for (k, v) in extra {
            r = r.header(*k, *v);
        }
        let req = match b {
            Some(v) => r
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => r.body(Body::empty()).unwrap(),
        };
        let res = self.app.clone().oneshot(req).await.unwrap();
        let st = res.status();
        let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn rest(
        &self,
        method: Method,
        path: &str,
        key: &str,
        b: Option<Value>,
    ) -> (StatusCode, Value) {
        self.json(method, path, key, &[], b).await
    }

    async fn mcp(&self, ak: &str, name: &str, args: Value) -> Value {
        let (st, v) = self
            .json(
                Method::POST,
                "/mcp",
                ak,
                &[("host", "localhost"), ("accept", "application/json, text/event-stream"), ("mcp-protocol-version", "2025-06-18")],
                Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{name}: {v}");
        assert_ne!(v["result"]["isError"], true, "{name}: {v}");
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap_or("null"))
            .unwrap_or(Value::Null)
    }

    async fn page(&self, path: &str) -> (StatusCode, String, Option<String>) {
        let res = self
            .app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let st = res.status();
        let loc = Some(location(&res)).filter(|l| !l.is_empty());
        (st, body(res).await, loc)
    }

    async fn form(
        &self,
        path: &str,
        csrf: &str,
        fields: &[(&str, &str)],
    ) -> (StatusCode, Option<String>) {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        ser.append_pair("_csrf", csrf);
        for (k, v) in fields {
            ser.append_pair(k, v);
        }
        let res = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(ser.finish()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let loc = Some(location(&res)).filter(|l| !l.is_empty());
        (res.status(), loc)
    }
}

fn token_of(portal_url: &str) -> String {
    portal_url.rsplit('/').next().unwrap().to_string()
}

#[tokio::test]
async fn full_dod_scenario() {
    let (db, _dir) = test_db().await;
    let cfg = test_config();
    let mailer = Arc::new(MemoryMailer::new());
    let secrets = Arc::new(cfg.secrets().unwrap());
    let state = AppState::new(db.clone(), Arc::new(cfg), secrets, mailer.clone()).unwrap();
    let w = World {
        app: router::build(state.clone()),
        state,
    };

    // Admin: account + plan + ak key (what `tular admin ...` does).
    let acc = accounts::find_or_create(&db, "owner@example.com", &[])
        .await
        .unwrap();
    let acc = accounts::set_plan(&db, &acc.id, Plan::Pro).await.unwrap();
    let (_, ak) = auth::create_key(&db, &acc.id, None, KeyKind::Ak, "admin-made")
        .await
        .unwrap();

    // MCP: site, promos, product, program, sk key.
    let site = w
        .mcp(
            &ak,
            "create_site",
            json!({"name": "Kelas Brian", "url": "https://kelas.example.com"}),
        )
        .await;
    let slug = site["slug"].as_str().unwrap().to_string();
    let early = w
        .mcp(&ak, "create_promo", json!({"site": slug, "name": "Early bird", "kind": "auto", "discount_type": "fixed_price", "value": 199000, "slots_total": 50, "priority": 10}))
        .await;
    let early_id = early["id"].as_str().unwrap().to_string();
    w.mcp(&ak, "create_promo", json!({"site": slug, "name": "Komunitas", "kind": "code", "discount_type": "percent", "value": 1000, "stackable": true, "code": "KOMUNITAS10"})).await;
    w.mcp(
        &ak,
        "upsert_product",
        json!({"site": slug, "sku": "kelas-ai", "name": "Kelas AI", "price": 499000}),
    )
    .await;
    let prog = w
        .mcp(&ak, "update_program", json!({"site": slug, "l1_type": "percent", "l1_value": 2000, "l2_type": "percent", "l2_value": 500, "buyer_discount_type": "percent", "buyer_discount_value": 500, "buyer_discount_stackable": true, "min_payout": 1000, "auto_enroll_buyers": true}))
        .await;
    assert_eq!(prog["l1_value"], 2000);
    assert_eq!(prog["l2_value"], 500);
    assert_eq!(prog["buyer_discount_value"], 500);
    let sk = w
        .mcp(
            &ak,
            "create_api_key",
            json!({"site": slug, "kind": "sk", "name": "server"}),
        )
        .await["raw"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(sk.starts_with("tular_sk_"));

    // Affiliate A via REST.
    let (st, a) = w
        .rest(
            Method::POST,
            "/v1/affiliates",
            &sk,
            Some(json!({"name": "Andi", "email": "andi@example.com", "code": "ANDI"})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{a}");
    let a_id = a["affiliate"]["id"].as_str().unwrap().to_string();
    let a_token = token_of(a["portal_url"].as_str().unwrap());

    // Buyer B: reserve quote with A's code, then conversion with quote_id.
    let (st, q) = w
        .rest(Method::POST, "/v1/quote", &sk, Some(json!({"items": [{"sku": "kelas-ai", "qty": 1}], "code": "ANDI", "customer": {"email": "budi@example.com", "name": "Budi"}, "checkout_ref": "co-b", "reserve": true})))
        .await;
    assert_eq!(st, StatusCode::OK, "{q}");
    assert_eq!(q["subtotal"], 499000);
    assert_eq!(
        q["total"], 189050,
        "199000 early bird then 5% buyer discount: {q}"
    );
    assert_eq!(q["discount_total"], 309950);
    assert_eq!(q["affiliate_code"], "ANDI");
    let (st, b) = w
        .rest(Method::POST, "/v1/conversions", &sk, Some(json!({"order_id": "B-1", "quote_id": q["quote_id"], "amount_paid": 189050, "customer": {"email": "budi@example.com", "name": "Budi"}})))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{b}");
    assert_eq!(b["created"], true);
    let b_portal = b["portal_url"]
        .as_str()
        .expect("B is auto-enrolled with a portal url")
        .to_string();
    let b_code = b["share_kit"]["code"].as_str().unwrap().to_string();
    let comms = b["commissions"].as_array().unwrap();
    assert_eq!(comms.len(), 1, "{b}");
    assert_eq!(comms[0]["level"], 1);
    assert_eq!(comms[0]["amount"], 37810); // 20% of 189050
    assert_eq!(comms[0]["affiliate_name"], "Andi");

    // Buyer C: ref = B's code and KOMUNITAS10.
    let (st, q) = w
        .rest(Method::POST, "/v1/quote", &sk, Some(json!({"items": [{"sku": "kelas-ai", "qty": 1}], "code": "KOMUNITAS10", "ref": b_code, "customer": {"email": "cici@example.com", "name": "Cici"}, "checkout_ref": "co-c", "reserve": true})))
        .await;
    assert_eq!(st, StatusCode::OK, "{q}");
    assert_eq!(q["total"], 170145, "199000 -> 179100 -> 170145: {q}");
    let (st, c) = w
        .rest(Method::POST, "/v1/conversions", &sk, Some(json!({"order_id": "C-1", "quote_id": q["quote_id"], "amount_paid": 170145, "customer": {"email": "cici@example.com", "name": "Cici"}})))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{c}");
    let c_id = c["conversion"]["id"].as_str().unwrap().to_string();
    let mut by_level: Vec<(i64, String, i64)> = c["commissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["level"].as_i64().unwrap(),
                x["affiliate_name"].as_str().unwrap().to_string(),
                x["amount"].as_i64().unwrap(),
            )
        })
        .collect();
    by_level.sort();
    assert_eq!(by_level.len(), 2, "{c}");
    assert_eq!(by_level[0].0, 1);
    assert_eq!(by_level[0].2, 34029); // B L1: 20% of 170145
    assert_eq!(by_level[1], (2, "Andi".to_string(), 8507)); // A L2: floor(5% of 170145)

    // Slots: 50 - 2 = 48.
    let (_, slots) = w
        .rest(
            Method::GET,
            &format!("/v1/promos/{early_id}/slots"),
            &sk,
            None,
        )
        .await;
    assert_eq!(slots["slots_used"], 2);
    assert_eq!(slots["remaining"], 48);

    // Hold period passes.
    let n = commissions::approve_due(&db, time::now() + 15 * 86_400)
        .await
        .unwrap();
    assert_eq!(n, 3);

    // A and B set payout details and request payouts through the portal.
    let b_token = token_of(&b_portal);
    for (token, who) in [(&a_token, "Andi"), (&b_token, "Budi")] {
        let url = format!("/a/{token}");
        let (st, html, _) = w.page(&url).await;
        assert_eq!(st, StatusCode::OK);
        assert!(html.contains(&format!("Halo, {who}")), "{html}");
        let csrf = csrf_in(&html);
        let (st, loc) = w
            .form(
                &url,
                &csrf,
                &[
                    ("do", "details"),
                    ("method", "ewallet"),
                    ("provider", "DANA"),
                    ("account_number", "08123456789"),
                    ("account_name", who),
                ],
            )
            .await;
        assert_eq!(st, StatusCode::SEE_OTHER, "details for {who}");
        assert_eq!(loc.unwrap(), format!("{url}?ok=details"));
        let (st, loc) = w.form(&url, &csrf, &[("do", "payout")]).await;
        assert_eq!(st, StatusCode::SEE_OTHER);
        assert_eq!(loc.unwrap(), format!("{url}?ok=requested"));
    }

    // Owner sees both requests and marks them paid.
    let (_, pl) = w
        .rest(Method::GET, "/v1/payouts?status=requested", &sk, None)
        .await;
    let payouts = pl["data"].as_array().unwrap();
    assert_eq!(payouts.len(), 2, "{pl}");
    let mut amounts: Vec<i64> = payouts
        .iter()
        .map(|p| p["amount"].as_i64().unwrap())
        .collect();
    amounts.sort();
    assert_eq!(amounts, vec![34029, 37810 + 8507]);
    for p in payouts {
        let id = p["id"].as_str().unwrap();
        let (st, r) = w
            .rest(
                Method::POST,
                &format!("/v1/payouts/{id}/mark-paid"),
                &sk,
                Some(json!({"note": "TRF-1"})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{r}");
        assert_eq!(r["status"], "paid");
    }

    // Portals show paid.
    let (_, html, _) = w.page(&format!("/a/{a_token}")).await;
    assert!(html.contains("Rp46.317"), "A paid total: {html}");
    assert!(html.contains("Dibayar") || html.contains("dibayar"));
    let (_, html, _) = w.page(&format!("/a/{b_token}")).await;
    assert!(html.contains("Rp34.029"), "B paid total: {html}");

    // Refund of C after paid: adjustments for B (L1) and A (L2).
    let (st, r) = w
        .rest(
            Method::POST,
            &format!("/v1/conversions/{c_id}/refund"),
            &sk,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(r["status"], "refunded");
    let (_, cl) = w
        .rest(Method::GET, "/v1/commissions?limit=200", &sk, None)
        .await;
    let mut adj: Vec<i64> = cl["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "adjustment")
        .map(|x| x["amount"].as_i64().unwrap())
        .collect();
    adj.sort();
    assert_eq!(adj, vec![-34029, -8507]);
    for x in cl["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "adjustment")
    {
        assert_eq!(x["status"], "approved");
    }
    // Slot released: 49 remain.
    let (_, slots) = w
        .rest(
            Method::GET,
            &format!("/v1/promos/{early_id}/slots"),
            &sk,
            None,
        )
        .await;
    assert_eq!(slots["remaining"], 49);
    // A's balance: 46317 paid, adjustment -8507 on the books.
    let (_, aff) = w
        .rest(Method::GET, &format!("/v1/affiliates/{a_id}"), &sk, None)
        .await;
    assert_eq!(aff["stats"]["paid"], 46317);
    assert_eq!(aff["stats"]["available"], -8507);
    // Refunding twice conflicts.
    let (st, _) = w
        .rest(
            Method::POST,
            &format!("/v1/conversions/{c_id}/refund"),
            &sk,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let _ = &w.state;
}
