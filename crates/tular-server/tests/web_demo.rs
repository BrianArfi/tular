//! Live demo shop: `/demo` prefilled from env, `POST /demo/checkout`.
mod web_common;
use axum::http::{StatusCode, header};
use tular_core::{Plan, SiteCtx, products, products::ProductInput};
use tular_promo::{DiscountType, NewPromo, PromoKind, promos};
use tular_referral::{ProgramInput, program};
use web_common::*;

fn early_bird(slots: i64) -> NewPromo {
    NewPromo {
        name: "Early bird".into(),
        kind: PromoKind::Auto,
        discount_type: DiscountType::FixedPrice,
        value: 199_000,
        max_discount: None,
        min_subtotal: None,
        starts_at: None,
        ends_at: None,
        slots_total: Some(slots),
        per_customer_limit: None,
        product_skus: None,
        stackable: None,
        priority: None,
        code: None,
    }
}

async fn demo_harness() -> (H, SiteCtx, String) {
    let mut cfg = tular_core::testing::test_config();
    cfg.demo_site = Some("demo".into());
    cfg.demo_pk = Some("tular_pk_demokey123".into());
    let h = harness_with(cfg).await;
    let u = h.user("owner@mail.dev", Plan::Selfhost).await;
    let (site, ctx) = h.site_for(&u, "demo").await;
    assert_eq!(site.slug, "demo");
    program::upsert(
        &h.state.db,
        &ctx,
        ProgramInput {
            hold_days: Some(0),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    products::upsert(
        &h.state.db,
        &ctx,
        ProductInput {
            sku: "kelas-ai".into(),
            name: "Kelas AI untuk Pemula".into(),
            price: 499_000,
            active: Some(true),
        },
    )
    .await
    .unwrap();
    let promo = promos::create(&h.state.db, &h.state.cfg, &ctx, early_bird(5))
        .await
        .unwrap();
    (h, ctx, promo.id)
}

fn query_param(loc: &str, key: &str) -> Option<String> {
    let q = loc.split_once('?')?.1;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

#[tokio::test]
async fn checkout_is_404_when_demo_is_not_configured() {
    let h = harness().await;
    let res = h
        .post("/demo/checkout", None, None, &[("name", "Budi")])
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn demo_page_is_prefilled_only_when_configured() {
    let (h, _ctx, promo) = demo_harness().await;
    let mut cfg = (*h.state.cfg).clone();
    cfg.demo_promo = Some(promo.clone());
    let h2 = {
        let state = tular_server::AppState::new(
            h.state.db.clone(),
            std::sync::Arc::new(cfg),
            h.state.secrets.clone(),
            h.mailer.clone(),
        )
        .unwrap();
        (tular_server::router::build(state.clone()), state)
    };
    use tower::ServiceExt;
    let res =
        h2.0.clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/demo")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    let html = body(res).await;
    assert!(
        html.contains("data-demo-key=\"tular_pk_demokey123\""),
        "{html}"
    );
    assert!(html.contains(&format!("data-demo-promo=\"{promo}\"")));
    assert!(html.contains("data-demo-checkout=\"1\""));
    assert!(!html.contains("%%"), "no placeholder may leak");
    assert!(
        !html.contains("<script>") && !html.contains(" style=\""),
        "CSP"
    );

    // unset: static page, empty attributes, paste box markup still there as the fallback
    let h = harness().await;
    let html = body(h.get("/demo", None).await).await;
    assert!(html.contains("data-demo-key=\"\"") && html.contains("data-demo-checkout=\"\""));
    assert!(html.contains("id=\"setup\""));
    assert!(!html.contains("%%"));
}

#[tokio::test]
async fn checkout_records_a_purchase_and_uses_a_slot() {
    let (h, ctx, promo) = demo_harness().await;
    let res = h
        .post(
            "/demo/checkout",
            None,
            None,
            &[("name", "Budi"), ("ref", "")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let loc = location(&res);
    assert!(loc.starts_with("/demo/thank-you?"), "{loc}");
    let token = query_param(&loc, "t").expect("share token");
    let portal = query_param(&loc, "p").expect("portal path for a new buyer");
    assert!(portal.starts_with("/a/"), "{portal}");

    // slot counter moved: early bird price applied and one slot consumed
    let slots = promos::slots(&h.state.db, &ctx, &promo).await.unwrap();
    assert_eq!(slots.slots_used, 1);
    assert_eq!(slots.remaining, Some(4));

    let (order_id, email, amount, name): (String, String, i64, String) = sqlx::query_as(
        "SELECT c.order_id, cu.email, c.amount_paid, cu.name FROM conversions c
         JOIN customers cu ON cu.id = c.customer_id WHERE c.site_id = ?",
    )
    .bind(&ctx.site.id)
    .fetch_one(&h.state.db.read)
    .await
    .unwrap();
    assert!(order_id.starts_with("demo-"));
    assert!(email.starts_with("buyer-") && email.ends_with("@demo.invalid"));
    assert_eq!(amount, 199_000);
    assert_eq!(name, "Budi");

    // the thank-you page carries the share card and the portal link, server filled
    let page = body(h.get(&loc, None).await).await;
    assert!(page.contains(&format!("data-token=\"{token}\"")), "{page}");
    assert!(page.contains(&format!("data-portal=\"{portal}\"")));
    assert!(page.contains("data-tular-share"));
    assert!(page.contains("Lihat portal affiliate kamu"));
    // live mode also injects the demo key and the live flag, so demo.js renders the card by itself
    assert!(
        page.contains("data-demo-key=\"tular_pk_demokey123\""),
        "{page}"
    );
    assert!(page.contains("data-demo-checkout=\"1\""));
}

#[tokio::test]
async fn thank_you_has_no_demo_key_when_not_configured() {
    let h = harness().await;
    let page = body(h.get("/demo/thank-you?t=abc", None).await).await;
    assert!(page.contains("data-demo-key=\"\"") && page.contains("data-demo-checkout=\"\""));
}

#[tokio::test]
async fn second_buyer_with_a_ref_pays_the_first_one_commission() {
    let (h, ctx, promo) = demo_harness().await;
    let res = h
        .post("/demo/checkout", None, None, &[("name", "Ani")])
        .await;
    let token = query_param(&location(&res), "t").unwrap();
    let code: String = sqlx::query_scalar(
        "SELECT c.code FROM affiliates a JOIN codes c ON c.affiliate_id = a.id
         WHERE a.share_token = ? AND a.site_id = ?",
    )
    .bind(&token)
    .bind(&ctx.site.id)
    .fetch_one(&h.state.db.read)
    .await
    .unwrap();
    let first_aff: String = sqlx::query_scalar("SELECT id FROM affiliates WHERE share_token = ?")
        .bind(&token)
        .fetch_one(&h.state.db.read)
        .await
        .unwrap();

    let res = h
        .post(
            "/demo/checkout",
            None,
            None,
            &[("name", "Budi"), ("ref", &code)],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(query_param(&location(&res), "t").is_some());
    let (n, amount): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(amount), 0) FROM commissions
         WHERE affiliate_id = ? AND level = 1 AND kind = 'commission'",
    )
    .bind(&first_aff)
    .fetch_one(&h.state.db.read)
    .await
    .unwrap();
    assert_eq!(n, 1, "first buyer earns L1 on the second purchase");
    assert!(amount > 0);
    assert_eq!(
        promos::slots(&h.state.db, &ctx, &promo)
            .await
            .unwrap()
            .slots_used,
        2
    );
}

#[tokio::test]
async fn checkout_validates_the_name() {
    let (h, _ctx, _promo) = demo_harness().await;
    for bad in ["", "   "] {
        let res = h.post("/demo/checkout", None, None, &[("name", bad)]).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
    let long = "x".repeat(61);
    let res = h
        .post("/demo/checkout", None, None, &[("name", &long)])
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let ok = "y".repeat(60);
    let res = h.post("/demo/checkout", None, None, &[("name", &ok)]).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn thank_you_ignores_hostile_query_values() {
    let h = harness().await;
    let res = h
        .get(
            "/demo/thank-you?t=%22%3E%3Cscript%3E&p=https%3A%2F%2Fevil.example%2Fa%2Fx",
            None,
        )
        .await;
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let page = body(res).await;
    assert!(!page.contains("evil.example"));
    assert!(!page.contains("<script>"));
    assert!(page.contains("data-token=\"\""));
}
