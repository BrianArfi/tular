//! Tests for locale storage, own SMTP storage and the SSRF guard.
use crate::{
    Locale, Plan, accounts, auth,
    config::Mode,
    mail, netguard,
    sites::{self, SMTP_MASK, SitePatch},
    testing::{seed, test_config, test_db},
};

#[tokio::test]
async fn locale_is_stored_for_accounts_and_sites() {
    let (db, _d) = test_db().await;
    let acc = accounts::find_or_create_with_locale(&db, "a@x.com", &[], Locale::En)
        .await
        .unwrap();
    assert_eq!(acc.locale, Locale::En);
    // An existing account keeps its language.
    let again = accounts::find_or_create_with_locale(&db, "a@x.com", &[], Locale::Id)
        .await
        .unwrap();
    assert_eq!(again.locale, Locale::En);
    assert_eq!(
        accounts::find_or_create(&db, "b@x.com", &[])
            .await
            .unwrap()
            .locale,
        Locale::Id
    );
    let acc = accounts::set_locale(&db, &acc.id, Locale::Id)
        .await
        .unwrap();
    assert_eq!(acc.locale, Locale::Id);

    // Login flow passes the negotiated locale.
    let raw = auth::create_login_token(&db, "c@x.com").await.unwrap();
    let c = auth::consume_login_token_with_locale(&db, &raw, &[], Locale::En)
        .await
        .unwrap();
    assert_eq!(c.locale, Locale::En);

    // A new site follows the account language unless told otherwise; the patch changes it.
    let cfg = test_config();
    let site = sites::create(
        &db,
        &cfg,
        &c,
        sites::NewSite {
            name: "Shop".into(),
            url: "https://shop.example.com".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(site.locale, Locale::En);
    let (_, _, ctx) = seed(&db, Plan::Free).await;
    assert_eq!(ctx.site.locale, Locale::Id);
    let updated = sites::update(
        &db,
        &cfg,
        &ctx,
        SitePatch {
            locale: Some(Locale::En),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.locale, Locale::En);
    // Other fields stay when the patch has no locale.
    let same = sites::update(&db, &cfg, &ctx, SitePatch::default())
        .await
        .unwrap();
    assert_eq!(same.locale, Locale::En);
}

#[tokio::test]
async fn smtp_is_encrypted_masked_and_never_serialized() {
    let (db, _d) = test_db().await;
    let mut cfg = test_config();
    cfg.mode = Mode::Selfhost; // loopback hosts allowed, like a developer machine
    let secrets = cfg.secrets().unwrap();
    let (_, _, ctx) = seed(&db, Plan::Free).await;

    let site = sites::set_smtp(
        &db,
        &cfg,
        &secrets,
        &ctx,
        "smtps://bot%40shop.com:s3cr3t-pw@127.0.0.1:465",
        Some("Shop <hello@shop.com>"),
    )
    .await
    .unwrap();
    assert!(site.has_smtp());
    let stored = site.smtp_url_enc.clone().unwrap();
    assert!(!stored.contains("s3cr3t"), "ciphertext only");
    let raw: String = sqlx::query_scalar("SELECT smtp_url_enc FROM sites WHERE id = ?")
        .bind(&site.id)
        .fetch_one(&db.read)
        .await
        .unwrap();
    assert!(!raw.contains("s3cr3t") && !raw.contains("127.0.0.1"));

    // JSON shows a bool only.
    let json = serde_json::to_value(&site).unwrap();
    assert_eq!(json["has_smtp"], true);
    assert!(json.get("smtp_url_enc").is_none());
    assert!(!json.to_string().contains("s3cr3t"));
    assert_eq!(json["mail_from"], "Shop <hello@shop.com>");

    // Masked view never carries the password.
    let view = sites::smtp_view(&secrets, &site).unwrap();
    assert!(!view.masked_url.contains("s3cr3t"));
    assert!(view.masked_url.contains(SMTP_MASK));
    assert!(view.masked_url.contains("127.0.0.1:465"));

    // Saving the masked URL again keeps the stored password.
    let ctx2 = crate::SiteCtx {
        site: site.clone(),
        ..ctx.clone()
    };
    let site2 = sites::set_smtp(
        &db,
        &cfg,
        &secrets,
        &ctx2,
        &view.masked_url,
        Some("Shop <hello@shop.com>"),
    )
    .await
    .unwrap();
    let url = url::Url::parse(&sites::smtp_url(&secrets, &site2).unwrap().unwrap()).unwrap();
    assert_eq!(mail::smtp_password(&url), "s3cr3t-pw");
    assert_eq!(mail::smtp_user(&url), "bot@shop.com");
    assert_ne!(
        site2.smtp_url_enc, site.smtp_url_enc,
        "fresh nonce invalidates caches"
    );

    // Export has no SMTP secret.
    let export = accounts::export_json(&db, &ctx.account.id).await.unwrap();
    assert!(!export.to_string().contains("smtp_url_enc"));

    let cleared = sites::clear_smtp(&db, &ctx2).await.unwrap();
    assert!(!cleared.has_smtp() && cleared.mail_from.is_none());
}

#[tokio::test]
async fn smtp_validation() {
    let (db, _d) = test_db().await;
    let mut cfg = test_config();
    cfg.mode = Mode::Selfhost;
    let secrets = cfg.secrets().unwrap();
    let (_, _, ctx) = seed(&db, Plan::Free).await;
    for bad in [
        "",
        "not a url",
        "http://u:p@smtp.example.com:465",
        "smtps://u:p@smtp.example.com",
        "smtps://:465",
    ] {
        let e = sites::set_smtp(&db, &cfg, &secrets, &ctx, bad, Some("a@b.com"))
            .await
            .unwrap_err();
        assert!(
            matches!(&e, crate::Error::Validation { code, .. } if code == "invalid_smtp_url"),
            "{bad}: {e:?}"
        );
    }
    // From missing and the user is not an address.
    let e = sites::set_smtp(
        &db,
        &cfg,
        &secrets,
        &ctx,
        "smtps://user:pw@8.8.8.8:465",
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(&e, crate::Error::Validation { code, .. } if code == "invalid_mail_from"));
    // Mask without a stored password.
    let masked = format!("smtps://a%40b.com:{SMTP_MASK}@8.8.8.8:465");
    assert!(
        sites::set_smtp(&db, &cfg, &secrets, &ctx, &masked, None)
            .await
            .is_err()
    );
    // User is an address: From can be omitted.
    sites::set_smtp(
        &db,
        &cfg,
        &secrets,
        &ctx,
        "smtps://a%40b.com:pw@8.8.8.8:465",
        None,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn hosted_smtp_ssrf_guard() {
    let (db, _d) = test_db().await;
    let cfg = test_config(); // hosted
    assert!(cfg.is_hosted());
    let secrets = cfg.secrets().unwrap();
    let (_, _, ctx) = seed(&db, Plan::Pro).await;
    for host in [
        "127.0.0.1",
        "10.0.0.5",
        "192.168.1.1",
        "172.16.0.9",
        "169.254.169.254",
        "[::1]",
        "0.0.0.0",
        "100.64.0.1",
    ] {
        let url = format!("smtps://a%40b.com:pw@{host}:465");
        let e = sites::set_smtp(&db, &cfg, &secrets, &ctx, &url, None)
            .await
            .unwrap_err();
        assert!(
            matches!(&e, crate::Error::Validation { code, .. } if code == "blocked_destination"),
            "{host}: {e:?}"
        );
    }
    // A public address passes the guard (no connection is made when saving).
    sites::set_smtp(
        &db,
        &cfg,
        &secrets,
        &ctx,
        "smtps://a%40b.com:pw@8.8.8.8:465",
        None,
    )
    .await
    .unwrap();
    // Own host is blocked too.
    let mut own = test_config();
    own.base_url = "https://tular.example.org".into();
    assert!(
        netguard::check_host(&own, "tular.example.org", 465)
            .await
            .is_err()
    );
    // Selfhost: anything goes.
    let mut sh = test_config();
    sh.mode = Mode::Selfhost;
    netguard::check_host(&sh, "127.0.0.1", 25).await.unwrap();
    assert!(!netguard::is_public_ip("::ffff:10.0.0.1".parse().unwrap()));
    assert!(netguard::is_public_ip("1.1.1.1".parse().unwrap()));
}

#[test]
fn redact_hides_password() {
    let u = mail::parse_smtp_url("smtps://user:hunter22@smtp.example.com:465").unwrap();
    let msg = mail::redact_smtp("auth failed for hunter22 at smtps://user:hunter22@host", &u);
    assert!(!msg.contains("hunter22"));
}

#[tokio::test]
async fn own_smtp_emails_do_not_count_toward_quota() {
    let (db, _d) = test_db().await;
    let (acc, site, _) = seed(&db, Plan::Free).await;
    let mut conn = db.write.acquire().await.unwrap();
    let a = crate::jobs::enqueue(
        &mut conn,
        "send_email",
        Some(&site.id),
        serde_json::json!({}),
        0,
    )
    .await
    .unwrap();
    let b = crate::jobs::enqueue(
        &mut conn,
        "send_email",
        Some(&site.id),
        serde_json::json!({}),
        0,
    )
    .await
    .unwrap();
    drop(conn);
    crate::jobs::complete(&db, a).await.unwrap();
    crate::jobs::complete_via(&db, b, true).await.unwrap();
    let u = crate::limits::usage(&db, &acc).await.unwrap();
    assert_eq!(u.emails_this_month, 1);
}
