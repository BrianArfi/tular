//! Helpers for tests in this and dependent crates (feature `testing`).
use crate::{
    Account, Actor, Config, Db, Plan, Site, SiteCtx, accounts, config::Mode, crypto::random_token,
    sites,
};
use base64::{Engine, engine::general_purpose::STANDARD};

/// Fresh migrated database in a temp dir. Keep the `TempDir` alive for the test.
pub async fn test_db() -> (Db, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("test.db");
    let db = Db::open(path.to_str().expect("utf-8 temp path"))
        .await
        .expect("open test db");
    db.migrate().await.expect("migrate test db");
    (db, dir)
}

/// Hosted mode, fixed secret key, base URL `http://localhost:8080`.
pub fn test_config() -> Config {
    Config {
        bind: "127.0.0.1:0".into(),
        base_url: "http://localhost:8080".into(),
        database: String::new(),
        secret_key: Some(STANDARD.encode([42u8; 32])),
        mode: Mode::Hosted,
        branding: true,
        smtp_url: None,
        mail_from: "Tular <noreply@localhost>".into(),
        admin_emails: vec![],
        upgrade_wa: "628123456789".into(),
        upgrade_email: String::new(),
        contact: "test@localhost".into(),
        trust_proxy: false,
        hold_minutes: 15,
        email_daily_cap: None,
        demo_site: None,
        demo_pk: None,
        demo_promo: None,
    }
}

/// Account on `plan` with one site (random slug), and a user-actor `SiteCtx` for it.
pub async fn seed(db: &Db, plan: Plan) -> (Account, Site, SiteCtx) {
    let cfg = test_config();
    let tag = random_token(6).to_lowercase().replace(['-', '_'], "x");
    let account = accounts::find_or_create(db, &format!("seed-{tag}@test.local"), &[])
        .await
        .expect("create account");
    let account = accounts::set_plan(db, &account.id, plan)
        .await
        .expect("set plan");
    let site = sites::create(
        db,
        &cfg,
        &account,
        sites::NewSite {
            name: format!("Seed Shop {tag}"),
            url: "https://shop.example.com".into(),
            ..Default::default()
        },
    )
    .await
    .expect("create site");
    let ctx = SiteCtx {
        site: site.clone(),
        account: account.clone(),
        actor: Actor::User(account.id.clone()),
        key_kind: None,
    };
    (account, site, ctx)
}
