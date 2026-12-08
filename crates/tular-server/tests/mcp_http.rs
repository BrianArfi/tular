mod api_common;
use api_common::*;
use axum::http::{Method, StatusCode, header};
use serde_json::{Value, json};
use tular_core::Plan;

const TOOLS: [&str; 32] = [
    "whoami",
    "list_sites",
    "create_site",
    "update_site",
    "create_api_key",
    "list_products",
    "upsert_product",
    "list_promos",
    "create_promo",
    "update_promo",
    "promo_stats",
    "create_codes",
    "list_codes",
    "quote",
    "get_program",
    "update_program",
    "list_affiliates",
    "create_affiliate",
    "update_affiliate",
    "record_conversion",
    "refund_conversion",
    "list_conversions",
    "list_payouts",
    "mark_payout_paid",
    "reject_payout",
    "list_templates",
    "update_template",
    "preview_template",
    "get_stats",
    "list_webhooks",
    "create_webhook",
    "delete_webhook",
];

/// One JSON-RPC call over HTTP (stateless, JSON responses).
async fn rpc(e: &Env, key: Option<&str>, id: u32, method: &str, params: Value) -> Reply {
    call(
        &e.app,
        Method::POST,
        "/mcp",
        key,
        &[
            ("host", "localhost"),
            ("accept", "application/json, text/event-stream"),
            ("mcp-protocol-version", "2025-06-18"),
        ],
        Some(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})),
    )
    .await
}

async fn tool(e: &Env, key: &str, name: &str, args: Value) -> (bool, Value) {
    let r = rpc(
        e,
        Some(key),
        7,
        "tools/call",
        json!({"name": name, "arguments": args}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{name}: {:?}", r.body);
    let res = &r.body["result"];
    assert!(res.is_object(), "{name}: {:?}", r.body);
    let is_error = res["isError"].as_bool().unwrap_or(false);
    let text = res["content"][0]["text"].as_str().unwrap_or("null");
    (is_error, serde_json::from_str(text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn no_key_is_401_and_pk_is_403() {
    let e = env(Plan::Pro).await;
    let r = rpc(&e, None, 1, "tools/list", json!({})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        r.headers[header::WWW_AUTHENTICATE],
        "Bearer realm=\"tular\""
    );
    let r = rpc(&e, Some("tular_ak_bogus"), 1, "tools/list", json!({})).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = rpc(&e, Some(&e.pk), 1, "tools/list", json!({})).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn initialize_and_list_everything() {
    let e = env(Plan::Pro).await;
    let r = rpc(
        &e,
        Some(&e.ak),
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}
        }),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["result"]["serverInfo"]["name"], "tular");
    assert!(
        r.body["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("basis points")
    );
    assert!(r.body["result"]["capabilities"]["tools"].is_object());

    let r = rpc(&e, Some(&e.ak), 2, "tools/list", json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let tools = r.body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 32);
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for t in TOOLS {
        assert!(names.contains(&t), "missing tool {t}");
    }
    for t in tools {
        assert!(!t["description"].as_str().unwrap().is_empty());
        assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
    }

    let r = rpc(&e, Some(&e.ak), 3, "resources/list", json!({})).await;
    assert_eq!(
        r.body["result"]["resources"][0]["uri"],
        "tular://docs/integration"
    );
    let r = rpc(
        &e,
        Some(&e.ak),
        4,
        "resources/read",
        json!({"uri": "tular://docs/integration"}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        r.body["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .len()
            > 200
    );

    let r = rpc(&e, Some(&e.ak), 5, "prompts/list", json!({})).await;
    assert_eq!(r.body["result"]["prompts"][0]["name"], "launch_promo");
    let r = rpc(
        &e,
        Some(&e.ak),
        6,
        "prompts/get",
        json!({"name": "launch_promo", "arguments": {
            "product": "Kelas AI", "normal_price": "499000", "early_bird_price": "199000",
            "early_bird_slots": "50", "community_code": "KOMUNITAS", "community_discount_percent": "10"
        }}),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let text = r.body["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("create_promo") && text.contains("199000") && text.contains("KOMUNITAS"));
    assert!(text.contains("value 1000"));
}

#[tokio::test]
async fn create_site_promo_quote_and_conversion_over_mcp() {
    let e = env(Plan::Pro).await;
    let k = e.ak.clone();

    let (err, me) = tool(&e, &k, "whoami", json!({})).await;
    assert!(!err, "{me}");
    assert_eq!(me["plan"], "pro");

    let (err, site) = tool(
        &e,
        &k,
        "create_site",
        json!({"name": "Toko MCP", "url": "https://mcp.example.com"}),
    )
    .await;
    assert!(!err, "{site}");
    assert_eq!(site["slug"], "toko-mcp");

    let (err, promo) = tool(
        &e,
        &k,
        "create_promo",
        json!({
            "site": "toko-mcp", "name": "Early bird", "kind": "auto",
            "discount_type": "fixed_price", "value": 199000, "slots_total": 2
        }),
    )
    .await;
    assert!(!err, "{promo}");
    assert_eq!(promo["slots_total"], 2);

    let (err, q) = tool(
        &e,
        &k,
        "quote",
        json!({"site": "toko-mcp", "subtotal": 499000, "reserve": true, "checkout_ref": "m1"}),
    )
    .await;
    assert!(!err, "{q}");
    assert_eq!(q["total"], 199000);
    let quote_id = q["quote_id"].as_str().unwrap().to_string();

    let (err, conv) = tool(
        &e,
        &k,
        "record_conversion",
        json!({"site": "toko-mcp", "order_id": "MCP-1", "quote_id": quote_id, "amount_paid": 199000}),
    )
    .await;
    assert!(!err, "{conv}");
    assert_eq!(conv["created"], true);
    assert_eq!(conv["conversion"]["source"], "mcp");
    let (_, again) = tool(
        &e,
        &k,
        "record_conversion",
        json!({"site": "toko-mcp", "order_id": "MCP-1", "amount_paid": 199000}),
    )
    .await;
    assert_eq!(again["created"], false);

    let (_, list) = tool(&e, &k, "list_conversions", json!({"site": "toko-mcp"})).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    let (_, st) = tool(&e, &k, "get_stats", json!({"site": "toko-mcp"})).await;
    assert_eq!(st["revenue"], 199000);
    let (_, p) = tool(&e, &k, "list_promos", json!({"site": "toko-mcp"})).await;
    assert_eq!(p["data"][0]["slots_used"], 1);
}

#[tokio::test]
async fn tool_errors_and_key_scoping() {
    let e = env(Plan::Pro).await;
    // ak without site: tool error with the REST body
    let (err, body) = tool(&e, &e.ak, "list_promos", json!({})).await;
    assert!(err);
    assert_eq!(body["error"]["code"], "site_required");
    // unknown site
    let (err, body) = tool(&e, &e.ak, "list_promos", json!({"site": "nope"})).await;
    assert!(err);
    assert_eq!(body["error"]["code"], "not_found");
    // bad arguments
    let (err, body) = tool(
        &e,
        &e.ak,
        "upsert_product",
        json!({"site": e.site.slug, "sku": "x"}),
    )
    .await;
    assert!(err);
    assert_eq!(body["error"]["code"], "invalid_arguments");
    // unknown tool
    let (err, body) = tool(&e, &e.ak, "no_such_tool", json!({})).await;
    assert!(err);
    assert_eq!(body["error"]["code"], "unknown_tool");

    // sk is bound to its site: no `site` needed, other sites refused, account tools refused
    let (err, body) = tool(&e, &e.sk, "list_promos", json!({})).await;
    assert!(!err, "{body}");
    let (other, _) = e.other_tenant().await;
    let (err, _) = tool(&e, &e.sk, "list_promos", json!({"site": other.slug})).await;
    assert!(err);
    let (err, body) = tool(
        &e,
        &e.sk,
        "create_site",
        json!({"name": "x", "url": "https://x.test"}),
    )
    .await;
    assert!(err);
    assert_eq!(body["error"]["code"], "account_key_required");
    let (_, sites) = tool(&e, &e.sk, "list_sites", json!({})).await;
    assert_eq!(sites["data"].as_array().unwrap().len(), 1);

    // domain errors keep the REST code (plan limit)
    let free = env(Plan::Free).await;
    let (err, body) = tool(
        &free,
        &free.ak,
        "create_site",
        json!({"name": "Dua", "url": "https://dua.example.com"}),
    )
    .await;
    assert!(err);
    assert_eq!(body["error"]["code"], "limit_exceeded");
}

#[tokio::test]
async fn remaining_tools_smoke() {
    let e = env(Plan::Pro).await;
    let s = e.site.slug.clone();
    let k = e.ak.clone();
    let ok = |(err, v): (bool, Value)| {
        assert!(!err, "{v}");
        v
    };
    ok(tool(&e, &k, "list_sites", json!({})).await);
    let site = ok(tool(
        &e,
        &k,
        "update_site",
        json!({"site": s, "allowed_origins": ["https://a.example.com"]}),
    )
    .await);
    assert_eq!(site["allowed_origins"][0], "https://a.example.com");
    let key = ok(tool(
        &e,
        &k,
        "create_api_key",
        json!({"site": s, "kind": "pk", "name": "w"}),
    )
    .await);
    assert!(key["raw"].as_str().unwrap().starts_with("tular_pk_"));
    ok(tool(
        &e,
        &k,
        "upsert_product",
        json!({"site": s, "sku": "kelas", "name": "Kelas", "price": 499000}),
    )
    .await);
    assert_eq!(
        ok(tool(&e, &k, "list_products", json!({"site": s})).await)["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let promo = ok(tool(&e, &k, "create_promo", json!({"site": s, "name": "K", "kind": "code", "discount_type": "percent", "value": 1000, "code": "KOMUNITAS"})).await);
    let pid = promo["id"].as_str().unwrap().to_string();
    let p = ok(tool(
        &e,
        &k,
        "update_promo",
        json!({"site": s, "id": pid, "status": "paused"}),
    )
    .await);
    assert_eq!(p["status"], "paused");
    ok(tool(&e, &k, "promo_stats", json!({"site": s, "id": pid})).await);
    let c = ok(tool(
        &e,
        &k,
        "create_codes",
        json!({"site": s, "promo_id": pid, "code": "EXTRA"}),
    )
    .await);
    assert_eq!(c["data"][0]["code"], "EXTRA");
    assert_eq!(
        ok(tool(&e, &k, "list_codes", json!({"site": s, "promo_id": pid})).await)["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert!(ok(tool(&e, &k, "get_program", json!({"site": s})).await)["program"].is_null());
    let prog = ok(tool(
        &e,
        &k,
        "update_program",
        json!({"site": s, "l1_value": 2000}),
    )
    .await);
    assert_eq!(prog["l1_value"], 2000);
    let aff = ok(tool(
        &e,
        &k,
        "create_affiliate",
        json!({"site": s, "name": "Andi", "email": "andi@x.test"}),
    )
    .await);
    let aid = aff["affiliate"]["id"].as_str().unwrap().to_string();
    let code = aff["affiliate"]["code"].as_str().unwrap().to_string();
    ok(tool(
        &e,
        &k,
        "update_affiliate",
        json!({"site": s, "id": aid, "name": "Andi B"}),
    )
    .await);
    assert_eq!(
        ok(tool(&e, &k, "list_affiliates", json!({"site": s, "q": "andi"})).await)["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let conv = ok(tool(&e, &k, "record_conversion", json!({"site": s, "order_id": "X1", "amount_paid": 100000, "code": code, "customer": {"email": "b@x.test"}})).await);
    let cid = conv["conversion"]["id"].as_str().unwrap().to_string();
    assert_eq!(conv["commissions"][0]["amount"], 20000);
    let refunded = ok(tool(&e, &k, "refund_conversion", json!({"site": s, "id": cid})).await);
    assert_eq!(refunded["status"], "refunded");
    ok(tool(&e, &k, "list_payouts", json!({"site": s})).await);
    let (err, body) = tool(
        &e,
        &k,
        "mark_payout_paid",
        json!({"site": s, "id": "pay_nope"}),
    )
    .await;
    assert!(err);
    assert_eq!(body["error"]["code"], "not_found");
    let (err, _) = tool(
        &e,
        &k,
        "reject_payout",
        json!({"site": s, "id": "pay_nope"}),
    )
    .await;
    assert!(err);

    assert_eq!(
        ok(tool(&e, &k, "list_templates", json!({"site": s})).await)["data"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    ok(tool(
        &e,
        &k,
        "update_template",
        json!({"site": s, "kind": "share", "body": "Pakai {link}"}),
    )
    .await);
    let pv = ok(tool(
        &e,
        &k,
        "preview_template",
        json!({"site": s, "kind": "share", "body": "Coba {kode}"}),
    )
    .await);
    assert!(pv["body"].as_str().unwrap().starts_with("Coba "));

    let wh = ok(tool(
        &e,
        &k,
        "create_webhook",
        json!({"site": s, "url": "https://8.8.8.8/h"}),
    )
    .await);
    assert!(wh["secret"].as_str().unwrap().starts_with("whsec_"));
    assert_eq!(
        ok(tool(&e, &k, "list_webhooks", json!({"site": s})).await)["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let id = wh["webhook"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        ok(tool(&e, &k, "delete_webhook", json!({"site": s, "id": id})).await)["deleted"],
        true
    );
}

#[tokio::test]
async fn notifications_and_missing_protocol_header_work() {
    let e = env(Plan::Pro).await;
    let r = call(
        &e.app,
        Method::POST,
        "/mcp",
        Some(&e.sk),
        &[
            ("host", "localhost"),
            ("accept", "application/json, text/event-stream"),
        ],
        Some(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    let r = call(
        &e.app,
        Method::POST,
        "/mcp",
        Some(&e.sk),
        &[
            ("host", "localhost"),
            ("accept", "application/json, text/event-stream"),
        ],
        Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["result"]["tools"].as_array().unwrap().len(), 32);
}

/// rmcp's DNS-rebinding guard: only the TULAR_BASE_URL host and loopback may be addressed.
#[tokio::test]
async fn foreign_host_header_is_refused() {
    let e = env(Plan::Pro).await;
    let call_with_host = |host: &'static str| {
        let app = e.app.clone();
        let sk = e.sk.clone();
        async move {
            call(
                &app,
                Method::POST,
                "/mcp",
                Some(&sk),
                &[
                    ("host", host),
                    ("accept", "application/json, text/event-stream"),
                    ("mcp-protocol-version", "2025-06-18"),
                ],
                Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})),
            )
            .await
        }
    };
    assert_eq!(
        call_with_host("evil.example").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_with_host("localhost:8080").await.status,
        StatusCode::OK
    );
    assert_eq!(call_with_host("127.0.0.1:9").await.status, StatusCode::OK);
}

#[test]
fn allowed_hosts_follow_the_base_url() {
    let mut cfg = tular_core::testing::test_config();
    cfg.base_url = "https://tular.brianarfi.com".into();
    let hosts = tular_server::mcp::allowed_hosts(&cfg);
    assert!(hosts.contains(&"tular.brianarfi.com".to_string()));
    assert!(hosts.contains(&"localhost".to_string()) && hosts.contains(&"127.0.0.1".to_string()));
    cfg.base_url = "http://localhost:8080".into();
    let hosts = tular_server::mcp::allowed_hosts(&cfg);
    assert_eq!(hosts.iter().filter(|h| *h == "localhost").count(), 1);
}

/// The connector link `/mcp/k/{key}` (Claude Desktop, claude.ai, ChatGPT: URL only, no headers)
/// is the same server; a bad, unknown or public key in the path is refused.
#[tokio::test]
async fn connector_link_carries_the_key_in_the_path() {
    let e = env(Plan::Pro).await;
    let link = |key: &str| format!("/mcp/k/{key}");
    let send = |path: String| {
        let app = e.app.clone();
        async move {
            call(
                &app,
                Method::POST,
                &path,
                None,
                &[
                    ("host", "localhost"),
                    ("accept", "application/json, text/event-stream"),
                    ("mcp-protocol-version", "2025-06-18"),
                ],
                Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": "whoami", "arguments": {}}})),
            )
            .await
        }
    };
    let r = send(link(&e.ak)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        r.body["result"]["isError"].as_bool() != Some(true),
        "{:?}",
        r.body
    );
    let text = r.body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"plan\""), "{text}");
    let r = send(link(&e.sk)).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);

    for bad in ["tular_ak_bogus", "nope", "tular_ak_a%20b"] {
        let r = send(link(bad)).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{bad}");
    }
    let r = send(link(&e.pk)).await;
    assert_eq!(
        r.status,
        StatusCode::UNAUTHORIZED,
        "pk never works as a link"
    );
}
