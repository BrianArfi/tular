//! Database-backed tests for the core services.
use crate::{
    Actor, Error, KeyKind, Plan, SiteCtx, accounts, auth, jobs,
    limits::{self, LimitKind},
    products::{self, ProductInput},
    sites::{self, NewSite, SitePatch},
    testing::{seed, test_config, test_db},
    time,
};

fn new_site(name: &str) -> NewSite {
    NewSite {
        name: name.into(),
        url: "https://example.com".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn login_token_is_single_use() {
    let (db, _d) = test_db().await;
    let raw = auth::create_login_token(&db, "  Budi@Example.com ")
        .await
        .unwrap();
    // only the hash is stored
    let stored: Vec<(String,)> = sqlx::query_as("SELECT token_hash FROM login_tokens")
        .fetch_all(&db.read)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_ne!(stored[0].0, raw);

    let admins = vec!["budi@example.com".to_string()];
    let acc = auth::consume_login_token(&db, &raw, &admins).await.unwrap();
    assert_eq!(acc.email, "budi@example.com");
    assert!(acc.is_admin);
    assert!(acc.last_login_at.is_some());
    assert_eq!(acc.plan, Plan::Free);

    assert!(matches!(
        auth::consume_login_token(&db, &raw, &admins).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        auth::consume_login_token(&db, "bogus", &admins).await,
        Err(Error::Unauthorized)
    ));
}

#[tokio::test]
async fn login_token_expires() {
    let (db, _d) = test_db().await;
    let raw = auth::create_login_token(&db, "late@example.com")
        .await
        .unwrap();
    sqlx::query("UPDATE login_tokens SET expires_at = ?")
        .bind(time::now() - 1)
        .execute(&db.write)
        .await
        .unwrap();
    assert!(matches!(
        auth::consume_login_token(&db, &raw, &[]).await,
        Err(Error::Unauthorized)
    ));
}

#[tokio::test]
async fn session_lifecycle() {
    let (db, _d) = test_db().await;
    let acc = accounts::find_or_create(&db, "s@example.com", &[])
        .await
        .unwrap();
    let (raw, csrf) = auth::create_session(&db, &acc.id).await.unwrap();
    let (got, got_csrf) = auth::session(&db, &raw).await.unwrap();
    assert_eq!(got.id, acc.id);
    assert_eq!(got_csrf, csrf);

    auth::delete_session(&db, &raw).await.unwrap();
    assert!(matches!(
        auth::session(&db, &raw).await,
        Err(Error::Unauthorized)
    ));

    let (raw2, _) = auth::create_session(&db, &acc.id).await.unwrap();
    sqlx::query("UPDATE sessions SET expires_at = ?")
        .bind(time::now() - 5)
        .execute(&db.write)
        .await
        .unwrap();
    assert!(matches!(
        auth::session(&db, &raw2).await,
        Err(Error::Unauthorized)
    ));
}

#[tokio::test]
async fn api_key_lifecycle() {
    let (db, _d) = test_db().await;
    let (acc, site, _ctx) = seed(&db, Plan::Pro).await;

    let (info, raw) = auth::create_key(&db, &acc.id, Some(&site.id), KeyKind::Sk, "server")
        .await
        .unwrap();
    assert!(raw.starts_with("tular_sk_"));
    assert_eq!(raw.len(), "tular_sk_".len() + 32);
    assert_eq!(info.prefix, &raw[..16]);
    assert_eq!(info.site_id.as_deref(), Some(site.id.as_str()));

    // raw key is never stored, only its hash
    let (hash, prefix): (String, String) =
        sqlx::query_as("SELECT key_hash, prefix FROM api_keys WHERE id = ?")
            .bind(&info.id)
            .fetch_one(&db.read)
            .await
            .unwrap();
    assert_eq!(hash, crate::crypto::sha256_hex(&raw));
    assert_ne!(hash, raw);
    assert!(!raw.starts_with(&hash));
    assert_eq!(prefix.len(), 16);
    let dump: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM api_keys WHERE key_hash = ? OR name = ? OR prefix = ?",
    )
    .bind(&raw)
    .bind(&raw)
    .bind(&raw)
    .fetch_one(&db.read)
    .await
    .unwrap();
    assert_eq!(dump, 0);

    match auth::authenticate_key(&db, &raw).await.unwrap() {
        crate::Principal::Key { account, key } => {
            assert_eq!(account.id, acc.id);
            assert_eq!(key.id, info.id);
            assert_eq!(key.kind, KeyKind::Sk);
            assert!(key.last_used_at.is_some());
        }
        other => panic!("unexpected principal {other:?}"),
    }
    assert!(matches!(
        auth::authenticate_key(&db, "tular_sk_nope").await,
        Err(Error::Unauthorized)
    ));

    // account key rules
    assert!(
        auth::create_key(&db, &acc.id, Some(&site.id), KeyKind::Ak, "x")
            .await
            .is_err()
    );
    assert!(
        auth::create_key(&db, &acc.id, None, KeyKind::Pk, "x")
            .await
            .is_err()
    );
    let (ak, _) = auth::create_key(&db, &acc.id, None, KeyKind::Ak, "agent")
        .await
        .unwrap();
    assert!(ak.site_id.is_none());

    // other account's site is NotFound
    let (other, other_site, _) = seed(&db, Plan::Free).await;
    assert!(matches!(
        auth::create_key(&db, &acc.id, Some(&other_site.id), KeyKind::Pk, "x").await,
        Err(Error::NotFound)
    ));
    assert_ne!(other.id, acc.id);

    assert_eq!(auth::list_keys(&db, &acc.id, None).await.unwrap().len(), 2);
    assert_eq!(
        auth::list_keys(&db, &acc.id, Some(&site.id))
            .await
            .unwrap()
            .len(),
        1
    );

    // revoke
    assert!(matches!(
        auth::revoke_key(&db, &other.id, &info.id).await,
        Err(Error::NotFound)
    ));
    auth::revoke_key(&db, &acc.id, &info.id).await.unwrap();
    assert!(matches!(
        auth::authenticate_key(&db, &raw).await,
        Err(Error::Unauthorized)
    ));
    assert_eq!(auth::list_keys(&db, &acc.id, None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn last_used_is_throttled() {
    let (db, _d) = test_db().await;
    let (acc, site, _) = seed(&db, Plan::Pro).await;
    let (info, raw) = auth::create_key(&db, &acc.id, Some(&site.id), KeyKind::Pk, "")
        .await
        .unwrap();
    auth::authenticate_key(&db, &raw).await.unwrap();
    let first: Option<i64> = sqlx::query_scalar("SELECT last_used_at FROM api_keys WHERE id = ?")
        .bind(&info.id)
        .fetch_one(&db.read)
        .await
        .unwrap();
    sqlx::query("UPDATE api_keys SET last_used_at = last_used_at - 10 WHERE id = ?")
        .bind(&info.id)
        .execute(&db.write)
        .await
        .unwrap();
    auth::authenticate_key(&db, &raw).await.unwrap();
    let second: Option<i64> = sqlx::query_scalar("SELECT last_used_at FROM api_keys WHERE id = ?")
        .bind(&info.id)
        .fetch_one(&db.read)
        .await
        .unwrap();
    assert_eq!(
        second.unwrap(),
        first.unwrap() - 10,
        "within a minute: not rewritten"
    );
}

#[tokio::test]
async fn site_slug_generation_and_dedupe() {
    let (db, _d) = test_db().await;
    let cfg = test_config();
    let acc = accounts::find_or_create(&db, "owner@example.com", &[])
        .await
        .unwrap();
    let acc = accounts::set_plan(&db, &acc.id, Plan::Business)
        .await
        .unwrap();

    let a = sites::create(&db, &cfg, &acc, new_site("Toko Kopi Enak!"))
        .await
        .unwrap();
    assert_eq!(a.slug, "toko-kopi-enak");
    assert_eq!(a.currency, "IDR");
    assert_eq!(a.currency_exponent, 0);
    assert_eq!(a.timezone, "Asia/Jakarta");
    assert!(a.allowed_origins.is_empty());
    assert!(a.branding);
    let b = sites::create(&db, &cfg, &acc, new_site("Toko Kopi Enak"))
        .await
        .unwrap();
    assert_eq!(b.slug, "toko-kopi-enak-2");
    let c = sites::create(&db, &cfg, &acc, new_site("toko kopi enak"))
        .await
        .unwrap();
    assert_eq!(c.slug, "toko-kopi-enak-3");

    // long names are cut to 32 chars, dedupe still fits
    let long = "a".repeat(80);
    let l1 = sites::create(&db, &cfg, &acc, new_site(&long))
        .await
        .unwrap();
    let l2 = sites::create(&db, &cfg, &acc, new_site(&long))
        .await
        .unwrap();
    assert_eq!(l1.slug.len(), 32);
    assert_eq!(l2.slug.len(), 32);
    assert!(l2.slug.ends_with("-2"));

    // name with no usable characters
    let e = sites::create(&db, &cfg, &acc, new_site("!!!"))
        .await
        .unwrap();
    assert_eq!(e.slug, "site");

    // explicit slug: normalized, conflict when taken
    let mut ns = new_site("Whatever");
    ns.slug = Some("My Shop".into());
    let s = sites::create(&db, &cfg, &acc, ns.clone()).await.unwrap();
    assert_eq!(s.slug, "my-shop");
    assert!(matches!(
        sites::create(&db, &cfg, &acc, ns).await,
        Err(Error::Conflict(_))
    ));

    // validation
    let mut bad = new_site("X");
    bad.url = "ftp://example.com".into();
    assert!(matches!(
        sites::create(&db, &cfg, &acc, bad).await,
        Err(Error::Validation { .. })
    ));
    let mut bad = new_site("X");
    bad.timezone = Some("Mars/Base".into());
    assert!(sites::create(&db, &cfg, &acc, bad).await.is_err());
    let mut usd = new_site("Dollar Shop");
    usd.currency = Some("usd".into());
    let usd = sites::create(&db, &cfg, &acc, usd).await.unwrap();
    assert_eq!((usd.currency.as_str(), usd.currency_exponent), ("USD", 2));

    assert_eq!(
        sites::by_slug(&db, "toko-kopi-enak").await.unwrap().id,
        a.id
    );
    assert!(matches!(
        sites::by_slug(&db, "nope").await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn resolve_across_accounts_is_not_found() {
    let (db, _d) = test_db().await;
    let (acc_a, site_a, _) = seed(&db, Plan::Free).await;
    let (acc_b, site_b, _) = seed(&db, Plan::Free).await;

    assert_eq!(
        sites::resolve(&db, &acc_a, &site_a.slug).await.unwrap().id,
        site_a.id
    );
    assert_eq!(
        sites::resolve(&db, &acc_a, &site_a.id).await.unwrap().id,
        site_a.id
    );
    assert!(matches!(
        sites::resolve(&db, &acc_a, &site_b.slug).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        sites::resolve(&db, &acc_a, &site_b.id).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        sites::resolve(&db, &acc_b, &site_a.id).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn free_plan_allows_one_site_only() {
    let (db, _d) = test_db().await;
    let cfg = test_config();
    let (acc, _site, _) = seed(&db, Plan::Free).await;
    let err = sites::create(&db, &cfg, &acc, new_site("Second"))
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::LimitExceeded { limit: 1, .. }),
        "{err:?}"
    );

    // selfhost mode: no limits whatever the stored plan says
    let mut selfhost = test_config();
    selfhost.mode = crate::config::Mode::Selfhost;
    sites::create(&db, &selfhost, &acc, new_site("Second"))
        .await
        .unwrap();

    // pro allows 3
    let acc = accounts::set_plan(&db, &acc.id, Plan::Pro).await.unwrap();
    for i in 0..1 {
        sites::create(&db, &cfg, &acc, new_site(&format!("Extra {i}")))
            .await
            .unwrap();
    }
    assert!(matches!(
        sites::create(&db, &cfg, &acc, new_site("Over")).await,
        Err(Error::LimitExceeded { limit: 3, .. })
    ));
}

#[tokio::test]
async fn limits_by_plan() {
    let (db, _d) = test_db().await;
    let cfg = test_config();
    let (acc, site, _) = seed(&db, Plan::Free).await;
    let free = limits::for_plan(Plan::Free);
    assert_eq!(free.sites, Some(1));
    assert_eq!(free.active_promos, Some(5));
    assert_eq!(free.conversions_per_month, Some(200));
    assert_eq!(free.emails_per_month, Some(100));
    assert!(!free.bulk_codes && !free.csv_export && !free.remove_branding);
    let pro = limits::for_plan(Plan::Pro);
    assert_eq!(
        (pro.sites, pro.active_promos, pro.conversions_per_month),
        (Some(3), None, Some(2000))
    );
    assert_eq!(pro.emails_per_month, Some(1000));
    let biz = limits::for_plan(Plan::Business);
    assert_eq!((biz.sites, biz.emails_per_month), (Some(10), Some(5000)));
    assert_eq!(biz.conversions_per_month, Some(20_000));
    let sh = limits::for_plan(Plan::Selfhost);
    assert!(sh.sites.is_none() && sh.conversions_per_month.is_none() && sh.bulk_codes);

    for kind in [
        LimitKind::BulkCodes,
        LimitKind::CsvExport,
        LimitKind::RemoveBranding,
    ] {
        assert!(matches!(
            limits::check(&db, &cfg, &acc, kind).await,
            Err(Error::LimitExceeded { .. })
        ));
    }
    assert!(
        limits::check(&db, &cfg, &acc, LimitKind::ActivePromos)
            .await
            .is_ok()
    );

    // fill the promo allowance
    let now = time::now();
    for i in 0..5 {
        sqlx::query(
            "INSERT INTO promos (id, site_id, name, kind, discount_type, value, created_at, updated_at)
             VALUES (?, ?, 'p', 'auto', 'percent', 1000, ?, ?)",
        )
        .bind(format!("prm_{i}"))
        .bind(&site.id)
        .bind(now)
        .bind(now)
        .execute(&db.write)
        .await
        .unwrap();
    }
    assert!(matches!(
        limits::check(&db, &cfg, &acc, LimitKind::ActivePromos).await,
        Err(Error::LimitExceeded { limit: 5, .. })
    ));
    let u = limits::usage(&db, &acc).await.unwrap();
    assert_eq!(
        (
            u.sites,
            u.active_promos,
            u.conversions_this_month,
            u.emails_this_month
        ),
        (1, 5, 0, 0)
    );

    let pro = accounts::set_plan(&db, &acc.id, Plan::Pro).await.unwrap();
    assert!(
        limits::check(&db, &cfg, &pro, LimitKind::ActivePromos)
            .await
            .is_ok()
    );
    assert!(
        limits::check(&db, &cfg, &pro, LimitKind::BulkCodes)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn branding_rules() {
    let (db, _d) = test_db().await;
    let mut cfg = test_config();
    let (acc, site, ctx) = seed(&db, Plan::Free).await;

    // free: always on, and cannot be switched off
    assert!(limits::branding_on(&cfg, &acc, &site));
    let patch = SitePatch {
        branding: Some(false),
        ..Default::default()
    };
    assert!(matches!(
        sites::update(&db, &cfg, &ctx, patch.clone()).await,
        Err(Error::LimitExceeded { .. })
    ));

    let pro = accounts::set_plan(&db, &acc.id, Plan::Pro).await.unwrap();
    let pro_ctx = SiteCtx {
        account: pro.clone(),
        ..ctx.clone()
    };
    let updated = sites::update(&db, &cfg, &pro_ctx, patch).await.unwrap();
    assert!(!updated.branding);
    assert!(!limits::branding_on(&cfg, &pro, &updated));

    // selfhost: cfg.branding && site.branding
    cfg.mode = crate::config::Mode::Selfhost;
    assert!(!limits::branding_on(&cfg, &acc, &updated));
    assert!(!limits::branding_on(&cfg, &acc, &site) || cfg.branding);
    cfg.branding = false;
    assert!(!limits::branding_on(&cfg, &acc, &site));
}

#[tokio::test]
async fn site_update_normalizes_origins() {
    let (db, _d) = test_db().await;
    let cfg = test_config();
    let (_acc, _site, ctx) = seed(&db, Plan::Free).await;
    let s = sites::update(
        &db,
        &cfg,
        &ctx,
        SitePatch {
            name: Some("Renamed".into()),
            allowed_origins: Some(vec![
                "https://Shop.Example.com/".into(),
                "https://shop.example.com/path".into(),
                "http://localhost:3000".into(),
            ]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(s.name, "Renamed");
    assert_eq!(
        s.allowed_origins,
        vec!["https://shop.example.com", "http://localhost:3000"]
    );
    assert!(
        sites::update(
            &db,
            &cfg,
            &ctx,
            SitePatch {
                allowed_origins: Some(vec!["not an origin".into()]),
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn products_crud_is_site_scoped() {
    let (db, _d) = test_db().await;
    let (_, _, ctx_a) = seed(&db, Plan::Free).await;
    let (_, _, ctx_b) = seed(&db, Plan::Free).await;
    let input = |price| ProductInput {
        sku: "KURSUS-1".into(),
        name: "Kursus".into(),
        price,
        active: None,
    };
    let p = products::upsert(&db, &ctx_a, input(499_000)).await.unwrap();
    assert!(p.active);
    let p2 = products::upsert(&db, &ctx_a, input(199_000)).await.unwrap();
    assert_eq!(p.id, p2.id);
    assert_eq!(p2.price, 199_000);
    let off = products::upsert(
        &db,
        &ctx_a,
        ProductInput {
            active: Some(false),
            ..input(199_000)
        },
    )
    .await
    .unwrap();
    assert!(!off.active);
    // unset keeps the current value
    assert!(
        !products::upsert(&db, &ctx_a, input(150_000))
            .await
            .unwrap()
            .active
    );

    assert!(products::upsert(&db, &ctx_a, input(-1)).await.is_err());
    assert_eq!(products::list(&db, &ctx_a).await.unwrap().len(), 1);
    assert!(products::list(&db, &ctx_b).await.unwrap().is_empty());
    assert!(matches!(
        products::delete(&db, &ctx_b, &p.id).await,
        Err(Error::NotFound)
    ));
    products::delete(&db, &ctx_a, &p.id).await.unwrap();
    assert!(products::list(&db, &ctx_a).await.unwrap().is_empty());
}

#[tokio::test]
async fn accounts_profile_plan_export_delete() {
    let (db, _d) = test_db().await;
    let cfg = test_config();
    let (acc, site, ctx) = seed(&db, Plan::Free).await;

    let p = accounts::update_profile(&db, &acc.id, " Budi ", "0812-3456-7890", true)
        .await
        .unwrap();
    assert_eq!(p.name, "Budi");
    assert_eq!(p.wa, "6281234567890");
    assert!(p.onboarded && p.marketing_consent);
    assert!(
        accounts::update_profile(&db, &acc.id, "x", "123", false)
            .await
            .is_err()
    );

    let by_email = accounts::set_plan(&db, &acc.email.to_uppercase(), Plan::Business)
        .await
        .unwrap();
    assert_eq!(by_email.plan, Plan::Business);
    assert!(matches!(
        accounts::set_plan(&db, "nobody@example.com", Plan::Pro).await,
        Err(Error::NotFound)
    ));
    assert_eq!(accounts::effective_plan(&by_email, &cfg), Plan::Business);
    let mut sh = test_config();
    sh.mode = crate::config::Mode::Selfhost;
    assert_eq!(accounts::effective_plan(&by_email, &sh), Plan::Selfhost);

    products::upsert(
        &db,
        &ctx,
        ProductInput {
            sku: "A".into(),
            name: "A".into(),
            price: 1,
            active: None,
        },
    )
    .await
    .unwrap();
    let (_, raw) = auth::create_key(&db, &acc.id, Some(&site.id), KeyKind::Sk, "k")
        .await
        .unwrap();
    let mut conn = db.write.acquire().await.unwrap();
    jobs::enqueue(
        &mut conn,
        "send_email",
        Some(&site.id),
        serde_json::json!({}),
        0,
    )
    .await
    .unwrap();
    drop(conn);
    crate::audit::log(
        &db,
        Some(&acc.id),
        Some(&site.id),
        &Actor::System,
        "test",
        None,
        serde_json::json!({}),
    )
    .await
    .unwrap();

    let list = accounts::list_all(&db, 50, 0).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].sites, 1);

    let export = accounts::export_json(&db, &acc.id).await.unwrap();
    assert_eq!(export["account"]["email"], acc.email);
    assert_eq!(export["sites"].as_array().unwrap().len(), 1);
    assert_eq!(export["products"].as_array().unwrap().len(), 1);
    let text = export.to_string();
    assert!(!text.contains("key_hash"));
    assert!(!text.contains(&raw));

    accounts::delete(&db, &acc.id).await.unwrap();
    assert!(matches!(
        accounts::get(&db, &acc.id).await,
        Err(Error::NotFound)
    ));
    for t in ["sites", "products", "api_keys", "jobs", "audit_log"] {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {t}")))
            .fetch_one(&db.read)
            .await
            .unwrap();
        assert_eq!(n, 0, "{t} should be empty after delete");
    }
    assert!(matches!(
        accounts::delete(&db, &acc.id).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn email_validation() {
    let (db, _d) = test_db().await;
    for bad in ["", "no-at", "a@b", "@x.com", "a b@x.com", "a@@x.com"] {
        assert!(
            accounts::find_or_create(&db, bad, &[]).await.is_err(),
            "{bad}"
        );
    }
    let a = accounts::find_or_create(&db, "A@X.com", &[]).await.unwrap();
    let b = accounts::find_or_create(&db, "a@x.COM", &[]).await.unwrap();
    assert_eq!(a.id, b.id);
}

#[tokio::test]
async fn jobs_claim_complete_skip() {
    let (db, _d) = test_db().await;
    let mut conn = db.write.acquire().await.unwrap();
    let a = jobs::enqueue(&mut conn, "k", None, serde_json::json!({"n": 1}), 100)
        .await
        .unwrap();
    let b = jobs::enqueue(&mut conn, "k", None, serde_json::json!({"n": 2}), 200)
        .await
        .unwrap();
    let _later = jobs::enqueue(&mut conn, "k", None, serde_json::json!({"n": 3}), 9_999)
        .await
        .unwrap();
    drop(conn);

    let got = jobs::claim_due(&db, 250, 10).await.unwrap();
    assert_eq!(got.iter().map(|j| j.id).collect::<Vec<_>>(), vec![a, b]);
    assert!(
        got.iter()
            .all(|j| j.status == "running" && j.locked_until == Some(550))
    );
    assert_eq!(got[0].payload["n"], 1);
    // already claimed
    assert!(jobs::claim_due(&db, 250, 10).await.unwrap().is_empty());

    jobs::complete(&db, a).await.unwrap();
    jobs::skip(&db, b, "quota").await.unwrap();
    let rows: Vec<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT status, last_error, finished_at FROM jobs WHERE id IN (?, ?) ORDER BY id",
    )
    .bind(a)
    .bind(b)
    .fetch_all(&db.read)
    .await
    .unwrap();
    assert_eq!(rows[0].0, "done");
    assert!(rows[0].2.is_some());
    assert_eq!(
        rows[1],
        ("skipped".to_string(), Some("quota".to_string()), rows[1].2)
    );
    assert!(rows[1].2.is_some());
}

#[tokio::test]
async fn jobs_fail_backoff_and_give_up() {
    let (db, _d) = test_db().await;
    let mut conn = db.write.acquire().await.unwrap();
    let id = jobs::enqueue(&mut conn, "k", None, serde_json::json!({}), 0)
        .await
        .unwrap();
    drop(conn);
    sqlx::query("UPDATE jobs SET max_attempts = 3 WHERE id = ?")
        .bind(id)
        .execute(&db.write)
        .await
        .unwrap();

    let state = |db: crate::Db| async move {
        sqlx::query_as::<_, (String, i64, i64, Option<String>)>(
            "SELECT status, attempts, run_at, last_error FROM jobs WHERE id = ?",
        )
        .bind(id)
        .fetch_one(&db.read)
        .await
        .unwrap()
    };

    let now = 1_000;
    jobs::claim_due(&db, now, 1).await.unwrap();
    jobs::fail(&db, id, "boom 1", now).await.unwrap();
    assert_eq!(
        state(db.clone()).await,
        ("queued".into(), 1, now + 30, Some("boom 1".into()))
    );
    // not due before the backoff elapses
    assert!(jobs::claim_due(&db, now + 29, 1).await.unwrap().is_empty());

    jobs::claim_due(&db, now + 30, 1).await.unwrap();
    jobs::fail(&db, id, "boom 2", now + 30).await.unwrap();
    assert_eq!(
        state(db.clone()).await,
        ("queued".into(), 2, now + 30 + 60, Some("boom 2".into()))
    );

    jobs::claim_due(&db, now + 90, 1).await.unwrap();
    jobs::fail(&db, id, "boom 3", now + 90).await.unwrap();
    let s = state(db.clone()).await;
    assert_eq!(
        (s.0.as_str(), s.1, s.3.as_deref()),
        ("failed", 3, Some("boom 3"))
    );
    assert!(
        jobs::claim_due(&db, i64::MAX / 2, 5)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        jobs::fail(&db, 9999, "x", 0).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn jobs_requeue_stale() {
    let (db, _d) = test_db().await;
    let mut conn = db.write.acquire().await.unwrap();
    let id = jobs::enqueue(&mut conn, "k", None, serde_json::json!({}), 0)
        .await
        .unwrap();
    drop(conn);
    jobs::claim_due(&db, 1_000, 1).await.unwrap(); // locked until 1300
    assert_eq!(jobs::requeue_stale(&db, 1_299).await.unwrap(), 0);
    assert_eq!(jobs::requeue_stale(&db, 1_301).await.unwrap(), 1);
    let again = jobs::claim_due(&db, 1_301, 1).await.unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].id, id);
}

#[tokio::test]
async fn jobs_enqueue_rolls_back_with_caller_transaction() {
    let (db, _d) = test_db().await;
    let mut tx = db.write.begin().await.unwrap();
    jobs::enqueue(&mut tx, "k", None, serde_json::json!({}), 0)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(jobs::claim_due(&db, 10, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn mail_memory_and_factory() {
    use crate::mail::{self, Email, Mailer, MemoryMailer};
    let m = MemoryMailer::new();
    m.send(Email {
        to: "a@b.co".into(),
        subject: "s".into(),
        text: "t".into(),
    })
    .await
    .unwrap();
    assert_eq!(m.take().len(), 1);
    assert!(m.take().is_empty());
    let cfg = test_config();
    let log = mail::from_config(&cfg);
    log.send(Email {
        to: "a@b.co".into(),
        subject: "s".into(),
        text: "t".into(),
    })
    .await
    .unwrap();
}
