//! Customer-facing pages follow `sites.locale`, not the viewer: portal, signup, login,
//! the demo shop in English, and the widget config.
mod web_common;
use axum::http::StatusCode;
use tular_core::{Locale, Plan, SiteCtx, sites};
use tular_referral::{
    AffiliateSource, CreatedAffiliate, NewAffiliate, ProgramInput, affiliates, program,
};
use web_common::*;

async fn en_setup(h: &H) -> (tular_core::Site, SiteCtx, CreatedAffiliate) {
    let u = h.user("owner-en@example.com", Plan::Free).await;
    let (_site, ctx) = h.site_for(&u, "Shop EN").await;
    let site = sites::update(
        &h.state.db,
        &h.state.cfg,
        &ctx,
        sites::SitePatch {
            locale: Some(Locale::En),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ctx = SiteCtx {
        site: site.clone(),
        ..ctx
    };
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

#[tokio::test]
async fn portal_renders_english_for_an_en_site() {
    let h = harness().await;
    let (_site, _ctx, aff) = en_setup(&h).await;
    let token = aff.portal_url.rsplit('/').next().unwrap().to_string();
    let page = body(h.get(&format!("/a/{token}"), None).await).await;
    assert!(page.contains("<html lang=\"en\">"), "{page}");
    assert!(page.contains("Hi, Rina"), "{page}");
    assert!(page.contains("Share your link"));
    assert!(page.contains("People you referred"));
    assert!(page.contains("Fill in your payment details below first."));
    assert!(page.contains("I just joined"), "share message is English");
    assert!(page.contains("Powered by"));
    assert!(!page.contains("Halo, Rina") && !page.contains("Bagikan link lo"));
    assert!(!page.contains("Salin"), "copy button is translated");
    assert!(!page.contains('\u{2014}') && !page.contains('\u{2013}'));
}

#[tokio::test]
async fn signup_and_login_render_english_for_an_en_site() {
    let h = harness().await;
    let (site, _ctx, _aff) = en_setup(&h).await;
    let join = body(h.get(&format!("/j/{}", site.slug), None).await).await;
    assert!(join.contains("<html lang=\"en\">"), "{join}");
    assert!(join.contains("Refer friends, earn commission"), "{join}");
    assert!(join.contains("Sign up as an affiliate"));
    assert!(!join.contains("Daftar jadi affiliate"));

    let url = format!("/j/{}", site.slug);
    let csrf = csrf_in(&join);
    let res = h.post(&url, None, Some(&csrf), &[("name", "")]).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let err = body(res).await;
    assert!(err.contains("Enter your name."), "{err}");

    let login = body(h.get(&format!("/a/login/{}", site.slug), None).await).await;
    assert!(login.contains("Get your portal link"), "{login}");
    assert!(login.contains("Send portal link"));
}

#[tokio::test]
async fn id_site_keeps_indonesian_portal_pages() {
    let h = harness().await;
    let u = h.user("owner-id@example.com", Plan::Free).await;
    let (site, ctx) = h.site_for(&u, "Toko ID").await;
    program::upsert(&h.state.db, &ctx, ProgramInput::default())
        .await
        .unwrap();
    let login = body(h.get(&format!("/a/login/{}", site.slug), None).await).await;
    assert!(login.contains("<html lang=\"id\">"), "{login}");
    assert!(login.contains("Minta link portal"));
}

#[tokio::test]
async fn english_demo_pages_are_served() {
    let h = harness().await;
    for path in ["/en/demo", "/en/demo/", "/en/demo/thank-you"] {
        let res = h.get(path, None).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        let html = body(res).await;
        assert!(html.contains("<html lang=\"en\">"), "{path}");
        assert!(
            !html.contains("%%DEMO") || path.ends_with("thank-you"),
            "{path}"
        );
        assert!(
            !html.contains("<script>") && !html.contains(" style=\""),
            "CSP {path}"
        );
        assert!(!html.contains('\u{2014}') && !html.contains('\u{2013}'));
    }
    let html = body(h.get("/en/demo", None).await).await;
    assert!(html.contains("AI Class for Beginners"));
    assert!(html.contains("{remaining} of {total} left"));
    assert!(
        html.contains("href=\"/demo\""),
        "link back to the Indonesian demo"
    );
    // the Indonesian demo links to the English one
    assert!(
        body(h.get("/demo", None).await)
            .await
            .contains("href=\"/en/demo\"")
    );
}

#[tokio::test]
async fn english_checkout_lands_on_the_english_thank_you_page() {
    let mut cfg = tular_core::testing::test_config();
    cfg.demo_site = Some("demo".into());
    cfg.demo_pk = Some("tular_pk_demokey123".into());
    let h = harness_with(cfg).await;
    let u = h.user("owner@mail.dev", Plan::Selfhost).await;
    let (site, ctx) = h.site_for(&u, "demo").await;
    assert_eq!(site.slug, "demo");
    program::upsert(&h.state.db, &ctx, ProgramInput::default())
        .await
        .unwrap();
    let res = h
        .post(
            "/demo/checkout",
            None,
            None,
            &[("name", "Budi"), ("lang", "en")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(
        location(&res).starts_with("/en/demo/thank-you?"),
        "{}",
        location(&res)
    );
    let page = body(h.get(&location(&res), None).await).await;
    assert!(page.contains("Open your affiliate portal"), "{page}");
    let res = h
        .post(
            "/demo/checkout",
            None,
            None,
            &[("name", ""), ("lang", "en")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}
