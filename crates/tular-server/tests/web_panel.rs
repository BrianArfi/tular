mod web_common;
use axum::http::{StatusCode, header};
use tular_core::{Plan, auth, time};
use tular_promo::{DiscountType, NewPromo, PromoKind, promos};
use tular_referral::{
    AffiliateSource, ConversionStatus, NewAffiliate, PayoutDetails, PayoutStatus, ProgramInput,
    affiliates, commissions, conversions, payouts, program,
};
use web_common::*;

fn new_promo(name: &str, value: i64) -> NewPromo {
    NewPromo {
        name: name.into(),
        kind: PromoKind::Auto,
        discount_type: DiscountType::Percent,
        value,
        max_discount: None,
        min_subtotal: None,
        starts_at: None,
        ends_at: None,
        slots_total: None,
        per_customer_limit: None,
        product_skus: None,
        stackable: None,
        priority: None,
        code: None,
    }
}

fn new_aff(name: &str, email: &str, code: &str) -> NewAffiliate {
    NewAffiliate {
        name: name.into(),
        email: Some(email.into()),
        phone: None,
        parent_code: None,
        code: Some(code.into()),
        status: None,
    }
}

/// Signing up is the whole onboarding: magic link, then the agent page with one button that
/// makes an account key and fills every snippet with it. The agent creates the site.
#[tokio::test]
async fn signup_lands_on_agent_page() {
    let h = harness().await;
    let res = h
        .post("/login", None, None, &[("email", "rina@example.com")])
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let mail = h.mailer.take().remove(0);
    let link = mail
        .text
        .lines()
        .find(|l| l.contains("/auth/verify?t="))
        .unwrap()
        .trim()
        .replace("http://localhost:8080", "");
    let token = link.split("t=").nth(1).unwrap().to_string();
    let res = h.post("/auth/verify", None, None, &[("t", &token)]).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&res), "/panel");
    let cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let raw = cookie
        .strip_prefix("tular_s=")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (acc, csrf) = auth::session(&h.state.db, &raw).await.unwrap();
    let u = User {
        account: acc,
        cookie: format!("tular_s={raw}"),
        csrf,
    };

    // No site yet: /panel and the old onboarding URL both go to the agent page.
    assert_eq!(location(&h.get("/panel", Some(&u)).await), "/panel/agent");
    assert_eq!(
        location(&h.get("/onboarding", Some(&u)).await),
        "/panel/agent"
    );

    let page = body(h.get("/panel/agent", Some(&u)).await).await;
    assert!(page.contains("Sambungin agent lo"), "{page}");
    assert!(page.contains("Bikin kunci agent"));
    assert!(
        page.contains("tular_ak_KUNCI_LO"),
        "placeholder until a key exists"
    );
    assert!(
        page.contains("/panel/sites/new"),
        "manual route stays reachable"
    );

    // One click, no form: the raw key shows once and fills the link, prompt and configs.
    let res = h.post_as("/panel/agent/key", &u, &[]).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
    let page = body(res).await;
    let key = page
        .split("tular_ak_")
        .nth(1)
        .map(|r| {
            format!(
                "tular_ak_{}",
                r.split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap()
            )
        })
        .unwrap();
    assert_eq!(key.len(), "tular_ak_".len() + 32, "{key}");
    assert!(page.contains(&format!("/mcp/k/{key}")), "connector link");
    assert!(
        page.contains(&format!("Bearer {key}")),
        "prompt and configs"
    );
    assert!(!page.contains("tular_ak_KUNCI_LO"));
    assert!(page.contains("Kunci agent 1"));

    // Stored as an account key, not tied to a site.
    let keys = auth::list_keys(&h.state.db, &u.account.id, None)
        .await
        .unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].kind, tular_core::KeyKind::Ak);

    // Coming back later: the key is no longer shown, only its prefix with a revoke button.
    let page = body(h.get("/panel/agent", Some(&u)).await).await;
    assert!(!page.contains(&key));
    assert!(page.contains(&keys[0].prefix));
    let res = h
        .post_as(&format!("/panel/agent/keys/{}/revoke", keys[0].id), &u, &[])
        .await;
    assert_eq!(location(&res), "/panel/agent?ok=revoked");
    assert!(
        auth::list_keys(&h.state.db, &u.account.id, None)
            .await
            .unwrap()
            .iter()
            .all(|k| k.revoked_at.is_some() || k.kind != tular_core::KeyKind::Ak)
    );

    // Once the agent made a site, /panel goes to it and the nav still leads with the agent page.
    let site = h.site_for(&u, "Kelas Rina").await.0;
    assert_eq!(
        location(&h.get("/panel", Some(&u)).await),
        format!("/panel/s/{}", site.slug)
    );
    let page = body(h.get(&format!("/panel/s/{}", site.slug), Some(&u)).await).await;
    assert!(page.contains("href=\"/panel/agent\""));
}

#[tokio::test]
async fn panel_requires_login() {
    let h = harness().await;
    let res = h.get("/panel/s/whatever", None).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&res), "/login");
}

#[tokio::test]
async fn every_panel_post_needs_csrf() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let s = &site.slug;
    let promo = promos::create(&h.state.db, &h.state.cfg, &ctx, new_promo("P", 1000))
        .await
        .unwrap();
    let posts = [
        "/panel/agent/key".to_string(),
        "/panel/agent/keys/key_x/revoke".to_string(),
        "/panel/sites/new".to_string(),
        "/panel/account/profile".to_string(),
        "/panel/account/delete".to_string(),
        "/logout".to_string(),
        format!("/panel/s/{s}/promos/new"),
        format!("/panel/s/{s}/promos/{}", promo.id),
        format!("/panel/s/{s}/codes"),
        format!("/panel/s/{s}/codes/cod_x/status"),
        format!("/panel/s/{s}/program"),
        format!("/panel/s/{s}/affiliates"),
        format!("/panel/s/{s}/affiliates/aff_x/update"),
        format!("/panel/s/{s}/affiliates/aff_x/rotate"),
        format!("/panel/s/{s}/conversions"),
        format!("/panel/s/{s}/conversions/cnv_x/refund"),
        format!("/panel/s/{s}/payouts/pay_x/mark-paid"),
        format!("/panel/s/{s}/payouts/pay_x/reject"),
        format!("/panel/s/{s}/messages/share"),
        format!("/panel/s/{s}/messages/share/preview"),
        format!("/panel/s/{s}/messages/share/reset"),
        format!("/panel/s/{s}/integrasi/keys"),
        format!("/panel/s/{s}/integrasi/keys/key_x/revoke"),
        format!("/panel/s/{s}/webhooks"),
        format!("/panel/s/{s}/webhooks/whk_x/delete"),
        format!("/panel/s/{s}/webhooks/whk_x/secret"),
        format!("/panel/s/{s}/settings"),
        format!("/panel/s/{s}/settings/products"),
        format!("/panel/s/{s}/settings/products/prd_x/delete"),
    ];
    for p in &posts {
        let res = h.post(p, Some(&u), None, &[("name", "x")]).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "no token: {p}");
        let res = h.post(p, Some(&u), Some("wrong"), &[("name", "x")]).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "wrong token: {p}");
    }
    // The header form (htmx) works as well.
    let req = axum::http::Request::builder()
        .method("POST")
        .uri(format!("/panel/s/{s}/messages/share/preview"))
        .header(header::COOKIE, &u.cookie)
        .header("x-csrf-token", &u.csrf)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(axum::body::Body::from("body=Halo+%7Bnama%7D"))
        .unwrap();
    let res = h.send(req).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(body(res).await.contains("Halo"));
}

#[tokio::test]
async fn create_promo_via_form() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let base = format!("/panel/s/{}/promos", site.slug);

    // Inline errors keep what was typed.
    let res = h
        .post_as(
            &format!("{base}/new"),
            &u,
            &[
                ("name", ""),
                ("kind", "auto"),
                ("discount_type", "percent"),
                ("value", "abc"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body(res).await;
    assert!(page.contains("Nama promo wajib diisi"));
    assert!(page.contains("Persen harus antara"));
    assert!(
        promos::list(&h.state.db, &ctx, None)
            .await
            .unwrap()
            .is_empty()
    );

    let res = h
        .post_as(
            &format!("{base}/new"),
            &u,
            &[
                ("name", "Early bird"),
                ("kind", "auto"),
                ("discount_type", "fixed_price"),
                ("value", "Rp 199.000"),
                ("min_subtotal", "100000"),
                ("per_customer_limit", "1"),
                ("slots_total", "50"),
                ("priority", "10"),
                ("starts_at", "2026-12-10T09:00"),
                ("ends_at", "2026-12-20T09:00"),
                ("product_skus", "KELAS-01, KELAS-02"),
                ("stackable", "on"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&res), format!("{base}?ok=created"));
    let list = promos::list(&h.state.db, &ctx, None).await.unwrap();
    assert_eq!(list.len(), 1);
    let p = &list[0];
    assert_eq!(p.value, 199_000);
    assert_eq!(p.discount_type, DiscountType::FixedPrice);
    assert_eq!(p.slots_total, Some(50));
    assert_eq!(p.per_customer_limit, Some(1));
    assert_eq!(p.min_subtotal, 100_000);
    assert_eq!(p.product_skus, vec!["KELAS-01", "KELAS-02"]);
    assert!(p.stackable);
    // 09:00 Jakarta = 02:00 UTC.
    assert_eq!(p.starts_at.as_deref(), Some("2026-12-10T02:00:00Z"));

    // A percent code promo with an immediate code, then edit it.
    let res = h
        .post_as(
            &format!("{base}/new"),
            &u,
            &[
                ("name", "Komunitas"),
                ("kind", "code"),
                ("discount_type", "percent"),
                ("value", "12,5"),
                ("max_discount", "50000"),
                ("code", "komunitas10"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let all = promos::list(&h.state.db, &ctx, None).await.unwrap();
    let code_promo = all.iter().find(|p| p.name == "Komunitas").unwrap();
    assert_eq!(code_promo.value, 1250);
    assert_eq!(code_promo.max_discount, Some(50_000));
    assert_eq!(code_promo.codes, vec!["KOMUNITAS10"]);

    let list_page = body(h.get(&base, Some(&u)).await).await;
    assert!(list_page.contains("Early bird") && list_page.contains("Harga jadi Rp199.000"));
    assert!(list_page.contains("12,5%"));

    let edit = format!("{base}/{}", code_promo.id);
    let page = body(h.get(&edit, Some(&u)).await).await;
    assert!(page.contains("value=\"12,5\""), "{page}");
    assert!(page.contains("hx-get"), "live slots counter is wired");
    let res = h
        .post_as(
            &edit,
            &u,
            &[
                ("name", "Komunitas VIP"),
                ("kind", "code"),
                ("discount_type", "percent"),
                ("value", "15"),
                ("status", "paused"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let after = promos::get(&h.state.db, &ctx, &code_promo.id)
        .await
        .unwrap();
    assert_eq!((after.name.as_str(), after.value), ("Komunitas VIP", 1500));
    assert_eq!(after.status.as_str(), "paused");
    assert_eq!(after.max_discount, None);

    // Live slots fragment.
    let frag = body(h.get(&format!("{edit}/slots"), Some(&u)).await).await;
    assert!(frag.contains("Tanpa batas slot"));
    let early = body(h.get(&format!("{base}/{}/slots", p.id), Some(&u)).await).await;
    assert!(early.contains("Sisa 50"), "{early}");
}

#[tokio::test]
async fn program_form_saves_everything() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Free).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let url = format!("/panel/s/{}/program", site.slug);
    let page = body(h.get(&url, Some(&u)).await).await;
    assert!(page.contains("Komisi lapis 1"));
    let res = h
        .post_as(
            &url,
            &u,
            &[
                ("status", "active"),
                ("l1_type", "percent"),
                ("l1_value", "25"),
                ("l2_type", "fixed"),
                ("l2_value", "5000"),
                ("buyer_discount_type", "percent"),
                ("buyer_discount_value", "7,5"),
                ("buyer_discount_max", "30000"),
                ("hold_days", "7"),
                ("cookie_days", "60"),
                ("attribution", "first_click"),
                ("min_payout", "75000"),
                ("open_signup", "on"),
                ("landing_url", "https://shop.example.com/promo"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let p = program::get(&h.state.db, &ctx).await.unwrap().unwrap();
    assert_eq!(
        (p.l1_value, p.l2_value, p.buyer_discount_value),
        (2500, 5000, 750)
    );
    assert_eq!((p.hold_days, p.cookie_days, p.min_payout), (7, 60, 75_000));
    assert_eq!(p.buyer_discount_max, Some(30_000));
    assert!(p.open_signup && !p.auto_enroll_buyers && !p.buyer_discount_stackable);
    assert_eq!(
        p.landing_url.as_deref(),
        Some("https://shop.example.com/promo")
    );
    // Bad input comes back inline.
    let res = h
        .post_as(&url, &u, &[("l1_value", "150"), ("l1_type", "percent")])
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("Persen harus antara 0 dan 100"));
}

/// Manual order through the form, with an affiliate code: order and commission appear.
#[tokio::test]
async fn manual_conversion_via_form() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    program::upsert(&h.state.db, &ctx, ProgramInput::default())
        .await
        .unwrap();
    let aff = affiliates::create(
        &h.state.db,
        &h.state.cfg,
        &h.state.secrets,
        &ctx,
        new_aff("Rina", "rina@example.com", "RINA"),
        AffiliateSource::Manual,
    )
    .await
    .unwrap();
    let url = format!("/panel/s/{}/conversions", site.slug);

    let res = h.post_as(&url, &u, &[("amount_paid", "abc")]).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("Tulis jumlah pakai angka"));

    let res = h
        .post_as(
            &url,
            &u,
            &[
                ("order_id", "INV-1"),
                ("amount_paid", "179100"),
                ("subtotal", "199000"),
                ("product_name", "Kelas Desain"),
                ("name", "Budi"),
                ("email", "budi@example.com"),
                ("code", "RINA"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&res), format!("{url}?ok=order"));
    let list = conversions::list(&h.state.db, &ctx, None, None, 10, None)
        .await
        .unwrap();
    assert_eq!(list.data.len(), 1);
    assert_eq!(list.data[0].amount_paid, 179_100);
    assert_eq!(
        list.data[0].affiliate_id.as_deref(),
        Some(aff.affiliate.id.as_str())
    );

    let coms = commissions::list(&h.state.db, &ctx, Default::default(), 10, None)
        .await
        .unwrap();
    // 20% of 179100 goes to Rina.
    assert!(
        coms.data
            .iter()
            .any(|c| c.amount == 35_820 && c.affiliate_id == aff.affiliate.id)
    );

    let page = body(h.get(&format!("{url}?ok=order"), Some(&u)).await).await;
    assert!(
        page.contains("INV-1") && page.contains("Rp179.100") && page.contains("Order tercatat")
    );

    // Same order id again: no second order, a clear note.
    let res = h
        .post_as(
            &url,
            &u,
            &[("order_id", "INV-1"), ("amount_paid", "179100")],
        )
        .await;
    assert_eq!(location(&res), format!("{url}?ok=order_replay"));

    // Refund is a plain POST (the button is two-step on the page itself).
    assert!(
        body(h.get(&url, Some(&u)).await)
            .await
            .contains("data-two-step")
    );
    let cid = &list.data[0].id;
    let res = h.post_as(&format!("{url}/{cid}/refund"), &u, &[]).await;
    assert_eq!(location(&res), format!("{url}?ok=refunded"));
    let c = conversions::get(&h.state.db, &ctx, cid).await.unwrap();
    assert_eq!(c.status, ConversionStatus::Refunded);
    // Twice is a flash error, not a crash.
    let res = h.post_as(&format!("{url}/{cid}/refund"), &u, &[]).await;
    assert_eq!(location(&res), format!("{url}?err=conflict"));
}

/// Affiliate requests a payout, the owner marks it paid from the panel.
#[tokio::test]
async fn payout_mark_paid_via_form() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    program::upsert(
        &h.state.db,
        &ctx,
        ProgramInput {
            hold_days: Some(0),
            min_payout: Some(1000),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let aff = affiliates::create(
        &h.state.db,
        &h.state.cfg,
        &h.state.secrets,
        &ctx,
        new_aff("Rina", "rina@example.com", "RINA"),
        AffiliateSource::Manual,
    )
    .await
    .unwrap();
    let url = format!("/panel/s/{}/conversions", site.slug);
    h.post_as(
        &url,
        &u,
        &[
            ("order_id", "A1"),
            ("amount_paid", "100000"),
            ("email", "x@example.com"),
            ("ref", "RINA"),
        ],
    )
    .await;
    commissions::approve_due(&h.state.db, time::now() + 10)
        .await
        .unwrap();
    affiliates::set_payout_details(
        &h.state.db,
        &h.state.secrets,
        &site.id,
        &aff.affiliate.id,
        PayoutDetails {
            method: "bank".into(),
            provider: "BCA".into(),
            account_number: "1234567890".into(),
            account_name: "Rina Dewi".into(),
        },
    )
    .await
    .unwrap();
    let pay = payouts::request(
        &h.state.db,
        &h.state.cfg,
        &h.state.secrets,
        &site.id,
        &aff.affiliate.id,
    )
    .await
    .unwrap();
    assert_eq!(pay.amount, 20_000);

    let pu = format!("/panel/s/{}/payouts", site.slug);
    let page = body(h.get(&pu, Some(&u)).await).await;
    assert!(page.contains("Rina") && page.contains("Rp20.000"));
    assert!(page.contains("BCA 1234567890, a.n. Rina Dewi"), "{page}");
    assert!(page.contains("Tandai dibayar"));

    let res = h
        .post_as(
            &format!("{pu}/{}/mark-paid", pay.id),
            &u,
            &[("note", "transfer BCA")],
        )
        .await;
    assert_eq!(location(&res), format!("{pu}?ok=paid"));
    let done = payouts::list(&h.state.db, &ctx, Some(PayoutStatus::Paid), 10, None)
        .await
        .unwrap();
    assert_eq!(done.data.len(), 1);
    assert_eq!(done.data[0].note, "transfer BCA");
    // Paid payouts cannot be rejected afterwards: flash error.
    let res = h.post_as(&format!("{pu}/{}/reject", pay.id), &u, &[]).await;
    assert!(location(&res).contains("?err="), "{}", location(&res));
    assert!(
        body(h.get(&format!("{pu}?status=paid"), Some(&u)).await)
            .await
            .contains("Dibayar")
    );
}

#[tokio::test]
async fn other_accounts_cannot_reach_a_site_by_slug() {
    let h = harness().await;
    let a = h.user("a@example.com", Plan::Pro).await;
    let b = h.user("b@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&a, "Toko A").await;
    let promo = promos::create(&h.state.db, &h.state.cfg, &ctx, new_promo("Rahasia", 500))
        .await
        .unwrap();
    let s = &site.slug;
    for p in [
        format!("/panel/s/{s}"),
        format!("/panel/s/{s}/promos"),
        format!("/panel/s/{s}/promos/{}", promo.id),
        format!("/panel/s/{s}/codes"),
        format!("/panel/s/{s}/program"),
        format!("/panel/s/{s}/affiliates"),
        format!("/panel/s/{s}/conversions"),
        format!("/panel/s/{s}/payouts"),
        format!("/panel/s/{s}/messages"),
        format!("/panel/s/{s}/integrasi"),
        format!("/panel/s/{s}/webhooks"),
        format!("/panel/s/{s}/settings"),
    ] {
        let res = h.get(&p, Some(&b)).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "GET {p}");
        let text = body(res).await;
        assert!(!text.contains("Rahasia"), "{p} leaked");
    }
    // Posting with B's own valid CSRF token against A's site is a 404 too, and changes nothing.
    let res = h
        .post_as(
            &format!("/panel/s/{s}/promos/{}", promo.id),
            &b,
            &[
                ("name", "Diretas"),
                ("kind", "auto"),
                ("discount_type", "percent"),
                ("value", "99"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let res = h
        .post_as(
            &format!("/panel/s/{s}/promos/new"),
            &b,
            &[("name", "Siluman"), ("value", "5")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let still = promos::get(&h.state.db, &ctx, &promo.id).await.unwrap();
    assert_eq!(still.name, "Rahasia");
    assert_eq!(
        promos::list(&h.state.db, &ctx, None).await.unwrap().len(),
        1
    );
    // A's own slug works for A.
    assert_eq!(
        h.get(&format!("/panel/s/{s}"), Some(&a)).await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn pages_render_for_the_owner() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, _ctx) = h.site_for(&u, "Toko A").await;
    let s = &site.slug;
    for (p, needle) in [
        (format!("/panel/s/{s}/promos"), "Belum ada promo"),
        (format!("/panel/s/{s}/promos/new"), "Promo baru"),
        (format!("/panel/s/{s}/codes"), "Kode promo"),
        (format!("/panel/s/{s}/affiliates"), "Belum ada affiliate"),
        (format!("/panel/s/{s}/conversions"), "Belum ada order"),
        (format!("/panel/s/{s}/payouts"), "Belum ada permintaan cair"),
        (format!("/panel/s/{s}/messages"), "Pesan ajak"),
        (format!("/panel/s/{s}/integrasi"), "/panel/agent"),
        ("/panel/agent".to_string(), "claude mcp add"),
        (format!("/panel/s/{s}/webhooks"), "Belum ada webhook"),
        (format!("/panel/s/{s}/settings"), "Zona waktu"),
        ("/panel/account".to_string(), "Ekspor JSON"),
        ("/panel/sites/new".to_string(), "Situs baru"),
    ] {
        let res = h.get(&p, Some(&u)).await;
        assert_eq!(res.status(), StatusCode::OK, "{p}");
        let text = body(res).await;
        assert!(text.contains(needle), "{p} should contain {needle}");
        assert!(
            !text.contains('\u{2014}') && !text.contains('\u{2013}'),
            "{p} has a dash char"
        );
    }
}

#[tokio::test]
async fn integrasi_keys_are_shown_once_and_revocable() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, _ctx) = h.site_for(&u, "Toko A").await;
    let url = format!("/panel/s/{}/integrasi", site.slug);
    let res = h
        .post_as(
            &format!("{url}/keys"),
            &u,
            &[("name", "Laptop"), ("kind", "sk")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let page = body(res).await;
    let raw = page
        .split("tular_sk_")
        .nth(1)
        .map(|r| format!("tular_sk_{}", r.chars().take(32).collect::<String>()))
        .unwrap();
    assert_eq!(raw.len(), "tular_sk_".len() + 32);
    // The key authenticates...
    assert!(auth::authenticate_key(&h.state.db, &raw).await.is_ok());
    // ...and the next page view only shows its prefix.
    let again = body(h.get(&url, Some(&u)).await).await;
    assert!(!again.contains(&raw));
    assert!(again.contains(&raw[..16]));
    let keys = auth::list_keys(&h.state.db, &u.account.id, None)
        .await
        .unwrap();
    let id = &keys[0].id;
    let res = h.post_as(&format!("{url}/keys/{id}/revoke"), &u, &[]).await;
    assert_eq!(location(&res), format!("{url}?ok=revoked"));
    assert!(auth::authenticate_key(&h.state.db, &raw).await.is_err());
    // Missing name is an inline error.
    let res = h
        .post_as(&format!("{url}/keys"), &u, &[("name", ""), ("kind", "pk")])
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn account_page_upgrade_export_delete() {
    let h = harness().await;
    let u = h.user("rina@example.com", Plan::Free).await;
    let (_site, _ctx) = h.site_for(&u, "Toko A").await;
    let page = body(h.get("/panel/account", Some(&u)).await).await;
    assert!(page.contains("https://wa.me/628123456789?text="), "{page}");
    assert!(page.contains("rina%40example.com") || page.contains("rina@example.com"));
    assert!(page.contains("Gratis"));
    assert!(page.contains("1 dari 1"), "usage bar for sites");

    let res = h.get("/panel/account/export.json", Some(&u)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("attachment")
    );
    let v: serde_json::Value = serde_json::from_str(&body(res).await).unwrap();
    assert!(v.to_string().contains("rina@example.com"));

    // Delete needs the typed email.
    let res = h
        .post_as(
            "/panel/account/delete",
            &u,
            &[("confirm_email", "salah@example.com")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        tular_core::accounts::get(&h.state.db, &u.account.id)
            .await
            .is_ok()
    );
    let res = h
        .post_as(
            "/panel/account/delete",
            &u,
            &[("confirm_email", "RINA@example.com")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(
        tular_core::accounts::get(&h.state.db, &u.account.id)
            .await
            .is_err()
    );
    // The session died with the account.
    assert_eq!(
        h.get("/panel", Some(&u)).await.status(),
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn messages_preview_and_save() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let url = format!("/panel/s/{}/messages", site.slug);
    let res = h
        .post_as(
            &format!("{url}/thank_you_email/preview"),
            &u,
            &[
                ("subject", "Hai {nama}"),
                ("body", "Terima kasih <b>{produk}</b>"),
                ("enabled", "on"),
            ],
        )
        .await;
    let frag = body(res).await;
    assert!(
        frag.contains("Hai") && (frag.contains("&lt;b&gt;") || frag.contains("&#60;b&#62;")),
        "escaped: {frag}"
    );
    let res = h
        .post_as(
            &format!("{url}/thank_you_email"),
            &u,
            &[
                ("subject", "Makasih"),
                ("body", "Isi baru {link}"),
                ("enabled", "on"),
            ],
        )
        .await;
    assert_eq!(location(&res), format!("{url}?ok=saved"));
    let list = tular_referral::templates::list(&h.state.db, &ctx)
        .await
        .unwrap();
    let t = list
        .iter()
        .find(|t| t.kind.as_str() == "thank_you_email")
        .unwrap();
    assert_eq!(
        (t.subject.as_str(), t.body.as_str()),
        ("Makasih", "Isi baru {link}")
    );
    assert!(!t.is_default);
    let res = h
        .post_as(&format!("{url}/thank_you_email/reset"), &u, &[])
        .await;
    assert_eq!(location(&res), format!("{url}?ok=reset"));
    // Unknown template kind is a 404.
    assert_eq!(
        h.post_as(&format!("{url}/nope"), &u, &[("body", "x")])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn settings_products_webhooks_and_codes() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let s = &site.slug;
    // Settings
    let res = h
        .post_as(
            &format!("/panel/s/{s}/settings"),
            &u,
            &[
                ("name", "Toko Baru"),
                ("url", "https://baru.example.com"),
                ("timezone", "Asia/Makassar"),
                (
                    "allowed_origins",
                    "https://baru.example.com\nhttps://www.baru.example.com",
                ),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let site2 = tular_core::sites::resolve(&h.state.db, &u.account, s)
        .await
        .unwrap();
    assert_eq!(site2.allowed_origins.len(), 2);
    assert!(!site2.branding, "Pro can switch branding off");
    let res = h
        .post_as(
            &format!("/panel/s/{s}/settings"),
            &u,
            &[
                ("name", "X"),
                ("url", "bukan url"),
                ("timezone", "Asia/Jakarta"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("URL harus diawali"));
    // Product
    let res = h
        .post_as(
            &format!("/panel/s/{s}/settings/products"),
            &u,
            &[
                ("sku", "KELAS-01"),
                ("product_name", "Kelas Desain"),
                ("price", "499.000"),
                ("active", "on"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = tular_core::products::list(&h.state.db, &ctx).await.unwrap();
    assert_eq!((list[0].sku.as_str(), list[0].price), ("KELAS-01", 499_000));
    let res = h
        .post_as(
            &format!("/panel/s/{s}/settings/products/{}/delete", list[0].id),
            &u,
            &[],
        )
        .await;
    assert_eq!(location(&res), format!("/panel/s/{s}/settings?ok=deleted"));
    // Webhook: https only in hosted mode.
    let res = h
        .post_as(
            &format!("/panel/s/{s}/webhooks"),
            &u,
            &[
                ("url", "http://example.com/x"),
                ("event_conversion_created", "on"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Codes: a code promo, then two codes (single and bulk) and a toggle.
    let res = h
        .post_as(
            &format!("/panel/s/{s}/promos/new"),
            &u,
            &[
                ("name", "Kode"),
                ("kind", "code"),
                ("discount_type", "percent"),
                ("value", "10"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let pid = promos::list(&h.state.db, &ctx, None).await.unwrap()[0]
        .id
        .clone();
    let res = h
        .post_as(
            &format!("/panel/s/{s}/codes"),
            &u,
            &[("promo_id", &pid), ("code", "HEMAT10")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let res = h
        .post_as(
            &format!("/panel/s/{s}/codes"),
            &u,
            &[("promo_id", &pid), ("count", "5"), ("prefix", "VIP")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let page = body(h.get(&format!("/panel/s/{s}/codes"), Some(&u)).await).await;
    assert!(page.contains("HEMAT10") && page.matches("VIP").count() >= 5);
    let codes = tular_promo::codes::list(&h.state.db, &ctx, None, None, 50, None)
        .await
        .unwrap();
    let hemat = codes.data.iter().find(|c| c.code == "HEMAT10").unwrap();
    let res = h
        .post_as(
            &format!("/panel/s/{s}/codes/{}/status", hemat.id),
            &u,
            &[("to", "disabled")],
        )
        .await;
    assert_eq!(location(&res), format!("/panel/s/{s}/codes?ok=status"));
    // Duplicate code is an inline error.
    let res = h
        .post_as(
            &format!("/panel/s/{s}/codes"),
            &u,
            &[("promo_id", &pid), ("code", "HEMAT10")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("sudah ada"));
}

#[tokio::test]
async fn affiliates_pages() {
    let h = harness().await;
    let u = h.user("a@example.com", Plan::Pro).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    let s = &site.slug;
    program::upsert(&h.state.db, &ctx, ProgramInput::default())
        .await
        .unwrap();
    let res = h
        .post_as(
            &format!("/panel/s/{s}/affiliates"),
            &u,
            &[
                ("name", "Rina"),
                ("email", "rina@example.com"),
                ("code", "RINA"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let page = body(res).await;
    assert!(
        page.contains("/a/") && page.contains("sudah jadi affiliate"),
        "portal url shown once"
    );
    let list = body(h.get(&format!("/panel/s/{s}/affiliates"), Some(&u)).await).await;
    assert!(
        list.contains("RINA") && !list.contains("/a/"),
        "list never shows tokens"
    );
    let a = affiliates::list(&h.state.db, &ctx, None, None, 10, None)
        .await
        .unwrap()
        .data
        .remove(0);
    let res = h
        .post_as(
            &format!("/panel/s/{s}/affiliates"),
            &u,
            &[("name", "Dobel"), ("email", "rina@example.com")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let d = body(
        h.get(&format!("/panel/s/{s}/affiliates/{}", a.id), Some(&u))
            .await,
    )
    .await;
    assert!(d.contains("Rina") && d.contains("Komisi tertahan"));
    let res = h
        .post_as(
            &format!("/panel/s/{s}/affiliates/{}/update", a.id),
            &u,
            &[
                ("name", "Rina D"),
                ("status", "blocked"),
                ("l1_value_override", "30"),
                ("l2_value_override", ""),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let a2 = affiliates::get(&h.state.db, &ctx, &a.id).await.unwrap();
    assert_eq!(
        (a2.name.as_str(), a2.l1_value_override),
        ("Rina D", Some(3000))
    );
    assert_eq!(a2.status, tular_referral::AffiliateStatus::Blocked);
    let res = h
        .post_as(&format!("/panel/s/{s}/affiliates/{}/rotate", a.id), &u, &[])
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(body(res).await.contains("Link portal baru"));
}

/// An English account sees the English panel; the ID | EN switch saves the language and
/// the very next page follows it.
#[tokio::test]
async fn english_panel_and_language_switch() {
    let h = harness().await;
    let u = h.user("en@example.com", Plan::Pro).await;
    let acc = tular_core::accounts::set_locale(&h.state.db, &u.account.id, tular_core::Locale::En)
        .await
        .unwrap();
    let u = h.session_for(acc).await;
    let (site, _ctx) = h.site_for(&u, "Shop EN").await;
    let s = &site.slug;
    for (path, en, id) in [
        (format!("/panel/s/{s}"), "Promos", "Pengaturan"),
        (format!("/panel/s/{s}/promos"), "Promos", "Tambah promo"),
        (format!("/panel/s/{s}/settings"), "Settings", "Pengaturan"),
        ("/panel/account".to_string(), "Account", "Akun kamu"),
    ] {
        let res = h.get(&path, Some(&u)).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        let page = body(res).await;
        assert!(page.contains("<html lang=\"en\""), "{path}: lang attr");
        assert!(page.contains(en), "{path}: expected {en}");
        assert!(!page.contains(id), "{path}: Indonesian leaked: {id}");
    }

    // Switch to Indonesian: saved on the account, next page is Indonesian.
    let res = h.post_as("/panel/lang", &u, &[("locale", "id")]).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let saved = tular_core::accounts::get(&h.state.db, &u.account.id)
        .await
        .unwrap();
    assert_eq!(saved.locale, tular_core::Locale::Id);
    let page = body(h.get(&format!("/panel/s/{s}/settings"), Some(&u)).await).await;
    assert!(page.contains("<html lang=\"id\""));
    assert!(page.contains("Pengaturan"));
}
