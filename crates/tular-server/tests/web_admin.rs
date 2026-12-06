mod web_common;
use axum::http::{StatusCode, header};
use tular_core::{Plan, accounts, testing::test_config};
use web_common::*;

#[tokio::test]
async fn admin_is_404_for_everyone_else() {
    let h = harness().await;
    let u = h.user("normal@example.com", Plan::Free).await;
    for p in ["/admin", "/admin/leads.csv"] {
        assert_eq!(
            h.get(p, Some(&u)).await.status(),
            StatusCode::NOT_FOUND,
            "{p}"
        );
    }
    // Logged out: sent to login like every other panel page.
    assert_eq!(h.get("/admin", None).await.status(), StatusCode::SEE_OTHER);
    let target = h.user("target@example.com", Plan::Free).await;
    let res = h
        .post_as(
            "/admin/plan",
            &u,
            &[("account", &target.account.id), ("plan", "business")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let t = accounts::get(&h.state.db, &target.account.id)
        .await
        .unwrap();
    assert_eq!(t.plan, Plan::Free, "plan unchanged");
    // The admin link is not shown to normal users.
    let (_s, _c) = h.site_for(&u, "Toko").await;
    assert!(
        !body(h.get("/panel/account", Some(&u)).await)
            .await
            .contains("href=\"/admin\"")
    );
}

#[tokio::test]
async fn admin_lists_accounts_sets_plans_and_exports_leads() {
    let mut cfg = test_config();
    cfg.admin_emails = vec!["boss@example.com".into()];
    let h = harness_with(cfg).await;
    let admin = h.user("boss@example.com", Plan::Selfhost).await;
    assert!(admin.account.is_admin);
    let a = h.user("rina@example.com", Plan::Free).await;
    accounts::update_profile(&h.state.db, &a.account.id, "Rina, D", "0812345678", true)
        .await
        .unwrap();
    let b = h.user("=cmd@example.com", Plan::Free).await;
    accounts::update_profile(&h.state.db, &b.account.id, "=HYPERLINK(\"x\")", "", false)
        .await
        .unwrap();

    let page = body(h.get("/admin", Some(&admin)).await).await;
    assert!(page.contains("rina@example.com") && page.contains("boss@example.com"));
    assert!(page.contains("href=\"/admin/leads.csv\""));

    // CSRF is required.
    let res = h
        .post(
            "/admin/plan",
            Some(&admin),
            None,
            &[("account", &a.account.id), ("plan", "pro")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = h
        .post_as(
            "/admin/plan",
            &admin,
            &[("account", &a.account.id), ("plan", "pro")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        accounts::get(&h.state.db, &a.account.id)
            .await
            .unwrap()
            .plan,
        Plan::Pro
    );
    let res = h
        .post_as(
            "/admin/plan",
            &admin,
            &[("account", &a.account.id), ("plan", "gold")],
        )
        .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = h.get("/admin/leads.csv", Some(&admin)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/csv")
    );
    let csv = body(res).await;
    let mut lines = csv.lines();
    let head = lines.next().unwrap();
    assert!(head.contains("marketing_consent"), "consent column: {head}");
    let rina = csv
        .lines()
        .find(|l| l.contains("rina@example.com"))
        .unwrap();
    assert!(
        rina.contains("\"Rina, D\"") && rina.contains(",yes,"),
        "{rina}"
    );
    // Formula injection is neutralised.
    let evil = csv.lines().find(|l| l.contains("cmd@example.com")).unwrap();
    assert!(evil.starts_with("\"'=cmd@example.com\""), "{evil}");
    assert!(evil.contains(",no,"));
}
