mod web_common;
use axum::http::{StatusCode, header};
use tular_core::{Plan, time};
use tular_referral::{
    AffiliateSource, CreatedAffiliate, NewAffiliate, ProgramInput, affiliates, commissions, program,
};
use web_common::*;

async fn setup(h: &H) -> (tular_core::Site, tular_core::SiteCtx, CreatedAffiliate) {
    let u = h.user("owner@example.com", Plan::Free).await;
    let (site, ctx) = h.site_for(&u, "Toko A").await;
    program::upsert(&h.state.db, &ctx, ProgramInput::default())
        .await
        .unwrap();
    let aff = affiliates::create(
        &h.state.db,
        &h.state.cfg,
        &h.state.secrets,
        &ctx,
        NewAffiliate {
            name: "Rina".into(),
            email: Some("rina@example.com".into()),
            phone: None,
            parent_code: None,
            code: Some("RINA".into()),
            status: None,
        },
        AffiliateSource::Manual,
    )
    .await
    .unwrap();
    (site, ctx, aff)
}

fn token_of(c: &CreatedAffiliate) -> String {
    c.portal_url.rsplit('/').next().unwrap().to_string()
}

async fn buy(h: &H, ctx: &tular_core::SiteCtx, order: &str, amount: i64) {
    tular_referral::conversions::record(
        &h.state.db,
        &h.state.cfg,
        &h.state.secrets,
        ctx,
        tular_referral::ConversionInput {
            order_id: order.into(),
            quote_id: None,
            amount_paid: amount,
            currency: None,
            customer: Some(tular_promo::CustomerInput {
                email: Some(format!("{order}@buyer.test")),
                phone: None,
                name: Some("Budi Santoso".into()),
            }),
            code: None,
            r#ref: Some("RINA".into()),
            product_name: Some("Kelas".into()),
            subtotal: None,
            occurred_at: None,
            metadata: None,
        },
        tular_referral::ConversionSource::Api,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn portal_shows_commission_after_conversion() {
    let h = harness().await;
    let (_site, ctx, aff) = setup(&h).await;
    let token = token_of(&aff);
    buy(&h, &ctx, "A1", 100_000).await;

    let res = h.get(&format!("/a/{token}"), None).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get("referrer-policy").unwrap(), "no-referrer");
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let page = body(res).await;
    assert!(page.contains("Halo, Rina"));
    // 20% of 100000 is held as pending.
    assert!(page.contains("Rp20.000"), "{page}");
    assert!(page.contains("Tertahan"));
    // Buyer name is masked.
    assert!(page.contains("Bu***") || page.contains("Bu"), "{page}");
    assert!(!page.contains("Budi Santoso"));
    // Share kit buttons.
    assert!(page.contains("https://wa.me/?text=") || page.contains("wa.me"));
    assert!(page.contains("t.me/share") || page.contains("telegram"));
    assert!(page.contains("twitter.com/intent") || page.contains("x.com/intent"));
    assert!(page.contains("data-copy"));
    // Free plan: branding badge.
    assert!(page.contains("Ditenagai"));
    // Request button is disabled with a reason until there is something to cash out.
    assert!(page.contains("disabled"));
    assert!(page.contains("Isi data pembayaran di bawah dulu"));

    // Unknown token is a 404.
    assert_eq!(
        h.get("/a/not-a-real-token", None).await.status(),
        StatusCode::NOT_FOUND
    );
    // A token that starts like the login route still resolves as a token.
    assert_eq!(
        h.get("/a/loginabc", None).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn portal_forms_need_their_csrf_token() {
    let h = harness().await;
    let (_site, ctx, aff) = setup(&h).await;
    let token = token_of(&aff);
    buy(&h, &ctx, "A1", 100_000).await;
    let url = format!("/a/{token}");

    // No token, wrong token: 403, nothing saved.
    let res = h.post(&url, None, None, &[("do", "details")]).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = h.post(&url, None, Some("nope"), &[("do", "payout")]).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let page = body(h.get(&url, None).await).await;
    let csrf = csrf_in(&page);

    // Bad details are inline errors.
    let res = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[("do", "details"), ("method", "bank")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body(res)
            .await
            .contains("Nama bank atau e-wallet wajib diisi")
    );

    // Below the minimum payout: refused with a flash, not a crash.
    let res = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[
                ("do", "details"),
                ("method", "ewallet"),
                ("provider", "DANA"),
                ("account_number", "0812345678"),
                ("account_name", "Rina Dewi"),
            ],
        )
        .await;
    assert_eq!(location(&res), format!("{url}?ok=details"));
    let page = body(h.get(&format!("{url}?ok=details"), None).await).await;
    assert!(page.contains("Data pembayaran tersimpan"));
    assert!(
        !page.contains("0812345678"),
        "stored payout details are never echoed"
    );
    assert!(page.contains("Saldo minimal"), "reason shown: {page}");
    // statuses are Indonesian labels, never the raw enum words
    assert!(page.contains("Tertahan"), "{page}");
    for raw in [
        ">pending<",
        ">approved<",
        ">paid<",
        ">reversed<",
        ">requested<",
        ">refunded<",
    ] {
        assert!(!page.contains(raw), "raw status {raw} leaked");
    }
    // tables stack into cards on phones: every cell carries its label
    assert!(page.contains("table-stack") && page.contains("data-label=\"Status\""));
    let res = h.post(&url, None, Some(&csrf), &[("do", "payout")]).await;
    assert!(
        location(&res).starts_with(&format!("{url}?err=")),
        "{}",
        location(&res)
    );
    let page = body(h.get(&location(&res), None).await).await;
    assert!(page.contains("flash-error"));

    // Once the commission is approved and above the minimum, the request goes through.
    program::upsert(
        &h.state.db,
        &_ctx_of(&h, &_site).await,
        ProgramInput {
            hold_days: Some(0),
            min_payout: Some(30_000),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    buy(&h, &ctx, "A2", 200_000).await;
    commissions::approve_due(&h.state.db, time::now() + 3_600)
        .await
        .unwrap();
    let page = body(h.get(&url, None).await).await;
    assert!(page.contains("Minta cairkan"));
    let res = h.post(&url, None, Some(&csrf), &[("do", "payout")]).await;
    assert_eq!(location(&res), format!("{url}?ok=requested"));
    let page = body(h.get(&location(&res), None).await).await;
    assert!(page.contains("Diajukan"));
}

async fn _ctx_of(h: &H, site: &tular_core::Site) -> tular_core::SiteCtx {
    let account = tular_core::accounts::get(&h.state.db, &site.account_id)
        .await
        .unwrap();
    tular_core::SiteCtx {
        site: site.clone(),
        account: account.clone(),
        actor: tular_core::Actor::User(account.id),
        key_kind: None,
    }
}

#[tokio::test]
async fn redirect_appends_ref_and_records_click() {
    let h = harness().await;
    let (site, ctx, _aff) = setup(&h).await;
    let count = |h: &H| {
        let db = h.state.db.clone();
        let sid = site.id.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM clicks WHERE site_id = ?")
                .bind(sid)
                .fetch_one(&db.read)
                .await
                .unwrap()
        }
    };
    assert_eq!(count(&h).await, 0);
    let res = h.get(&format!("/r/{}/rina", site.slug), None).await;
    assert_eq!(res.status(), StatusCode::FOUND);
    assert_eq!(
        location(&res),
        "https://shop.example.com/?ref=RINA&via=t",
        "uppercased code, via=t"
    );
    assert_eq!(count(&h).await, 1);

    // Landing page from the program wins, existing query is kept.
    program::upsert(
        &h.state.db,
        &ctx,
        ProgramInput {
            landing_url: Some(Some("https://shop.example.com/promo?utm=ig".into())),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let res = h.get(&format!("/r/{}/RINA", site.slug), None).await;
    assert_eq!(
        location(&res),
        "https://shop.example.com/promo?utm=ig&ref=RINA&via=t"
    );

    // Unknown code: plain site url, no ref, no click.
    let before = count(&h).await;
    let res = h.get(&format!("/r/{}/NOPE", site.slug), None).await;
    assert_eq!(res.status(), StatusCode::FOUND);
    assert_eq!(location(&res), "https://shop.example.com");
    assert_eq!(count(&h).await, before);
    // Unknown site: 404 page.
    assert_eq!(
        h.get("/r/no-such-site/RINA", None).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn affiliate_signup_page() {
    let h = harness().await;
    let (site, ctx, aff) = setup(&h).await;
    let url = format!("/j/{}", site.slug);

    let page = body(h.get(&format!("{url}?ref=rina"), None).await).await;
    assert!(page.contains("Ajak teman, dapat komisi"));
    assert!(
        page.contains("name=\"parent_code\" value=\"RINA\""),
        "ref sets the parent"
    );
    let csrf = csrf_in(&page);

    // No token: 403.
    let res = h.post(&url, None, None, &[("name", "Dewi")]).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    // Missing contact: inline error.
    let res = h.post(&url, None, Some(&csrf), &[("name", "Dewi")]).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("Isi email atau WhatsApp"));

    let res = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[
                ("name", "Dewi"),
                ("email", "dewi@example.com"),
                ("parent_code", "RINA"),
            ],
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    let page = body(res).await;
    assert!(page.contains("Lo sudah jadi affiliate"));
    assert!(page.contains("/a/"), "portal link shown once");
    let list = affiliates::list(&h.state.db, &ctx, None, Some("Dewi"), 10, None)
        .await
        .unwrap();
    assert_eq!(list.data.len(), 1);
    assert_eq!(
        list.data[0].parent_id.as_deref(),
        Some(aff.affiliate.id.as_str())
    );

    // Duplicate email: inline error.
    let res = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[("name", "Dewi 2"), ("email", "dewi@example.com")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Closed signup.
    program::upsert(
        &h.state.db,
        &ctx,
        ProgramInput {
            open_signup: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let page = body(h.get(&url, None).await).await;
    assert!(page.contains("Pendaftaran ditutup"));
    let res = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[("name", "Eko"), ("email", "eko@example.com")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body(res).await.contains("Pendaftaran ditutup"));
    // Unknown site is a 404.
    assert_eq!(h.get("/j/nope", None).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn portal_login_never_reveals_who_is_an_affiliate() {
    let h = harness().await;
    let (site, _ctx, aff) = setup(&h).await;
    let url = format!("/a/login/{}", site.slug);
    let page = body(h.get(&url, None).await).await;
    assert!(page.contains("Minta link portal"));
    let csrf = csrf_in(&page);
    assert_eq!(
        h.post(&url, None, None, &[("email", "rina@example.com")])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    h.mailer.take();
    let known = h
        .post(&url, None, Some(&csrf), &[("email", "rina@example.com")])
        .await;
    let unknown = h
        .post(
            &url,
            None,
            Some(&csrf),
            &[("email", "stranger@example.com")],
        )
        .await;
    assert_eq!(known.status(), unknown.status());
    let (a, b) = (body(known).await, body(unknown).await);
    assert!(a.contains("Cek email lo"));
    assert_eq!(a, b, "identical answer");
    let sent = h.mailer.take();
    assert_eq!(sent.len(), 1, "only the real affiliate gets a mail");
    assert_eq!(sent[0].to, "rina@example.com");
    // The old portal link died when a new one was issued.
    assert_eq!(
        h.get(&aff.portal_url.replace("http://localhost:8080", ""), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/a/login/nope", None).await.status(),
        StatusCode::NOT_FOUND
    );
}
