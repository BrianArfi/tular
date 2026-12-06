mod common;
use common::*;
use std::net::IpAddr;
use tular_core::{Error, Plan, SiteCtx, config::Mode, mail::MemoryMailer, sites, time};
use tular_promo::{
    CustomerInput, DiscountType, NewPromo, PromoKind, QuoteInput, QuoteMode, pricing, promos,
};
use tular_referral::*;

fn selfhost_cfg() -> tular_core::Config {
    let mut c = tular_core::testing::test_config();
    c.mode = Mode::Selfhost;
    c
}

fn nc(
    name: &str,
    email: Option<&str>,
    phone: Option<&str>,
    parent: Option<&str>,
    code: Option<&str>,
) -> NewAffiliate {
    NewAffiliate {
        name: name.into(),
        email: email.map(str::to_string),
        phone: phone.map(str::to_string),
        parent_code: parent.map(str::to_string),
        code: code.map(str::to_string),
        status: None,
    }
}

// ------------------------------------------------------------------ webhooks

#[test]
fn signature_fixed_vector() {
    // printf '1700000000.{"a":1}' | openssl dgst -sha256 -hmac whsec_test
    let sig = webhooks::sign("whsec_test", 1_700_000_000, r#"{"a":1}"#);
    assert_eq!(
        sig,
        "t=1700000000,v1=38877139021993b830af32feea6e18a8da83eb2f6e49ee50bd9e4cf4ca4d3789"
    );
    assert!(webhooks::verify_signature(
        "whsec_test",
        &sig,
        r#"{"a":1}"#,
        1_700_000_100,
        300
    ));
    assert!(!webhooks::verify_signature(
        "whsec_test",
        &sig,
        r#"{"a":2}"#,
        1_700_000_100,
        300
    ));
    assert!(!webhooks::verify_signature(
        "whsec_other",
        &sig,
        r#"{"a":1}"#,
        1_700_000_100,
        300
    ));
    assert!(!webhooks::verify_signature(
        "whsec_test",
        &sig,
        r#"{"a":1}"#,
        1_700_001_000,
        300
    ));
    assert!(!webhooks::verify_signature(
        "whsec_test",
        "garbage",
        r#"{"a":1}"#,
        1_700_000_100,
        300
    ));
}

#[test]
fn public_ip_table() {
    for bad in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.0.1",
        "169.254.169.254",
        "100.64.0.1",
        "100.127.255.254",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fe80::1",
        "fc00::1",
        "fd12:3456::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "198.18.0.1",
        "192.0.2.1",
    ] {
        assert!(
            !webhooks::is_public_ip(bad.parse::<IpAddr>().unwrap()),
            "{bad}"
        );
    }
    for good in [
        "8.8.8.8",
        "93.184.216.34",
        "1.1.1.1",
        "100.128.0.1",
        "172.32.0.1",
        "2606:4700:4700::1111",
    ] {
        assert!(
            webhooks::is_public_ip(good.parse::<IpAddr>().unwrap()),
            "{good}"
        );
    }
}

#[tokio::test]
async fn ssrf_guard_hosted_and_selfhost() {
    let e = env(Plan::Pro).await;
    for bad in [
        "http://93.184.216.34/hook",
        "https://127.0.0.1/hook",
        "https://10.0.0.5/hook",
        "https://192.168.1.1/hook",
        "https://169.254.169.254/latest",
        "https://100.64.0.1/x",
        "https://[::1]/hook",
        "https://0.0.0.0/",
        "https://localhost/hook",
        "https://user:pw@93.184.216.34/hook",
        "ftp://93.184.216.34/hook",
        "not a url",
    ] {
        let r = webhooks::create(&e.db, &e.cfg, &e.secrets, &e.ctx, bad, vec![]).await;
        assert!(matches!(r, Err(Error::Validation { .. })), "{bad}: {r:?}");
    }
    let ok = webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "https://93.184.216.34/hook",
        vec![],
    )
    .await
    .unwrap();
    assert!(ok.secret.starts_with("whsec_"));
    assert_eq!(ok.webhook.events, vec!["*"]);
    assert!(matches!(
        webhooks::create(
            &e.db,
            &e.cfg,
            &e.secrets,
            &e.ctx,
            "https://93.184.216.34/h",
            vec!["nope.event".into()]
        )
        .await,
        Err(Error::Validation { .. })
    ));
    assert_eq!(
        webhooks::secret(&e.db, &e.secrets, &e.ctx, &ok.webhook.id)
            .await
            .unwrap(),
        ok.secret
    );
    let enc: String = sqlx::query_scalar("SELECT secret_enc FROM webhooks WHERE id = ?")
        .bind(&ok.webhook.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert!(!enc.contains("whsec_"));

    // selfhost accepts local http
    webhooks::create(
        &e.db,
        &selfhost_cfg(),
        &e.secrets,
        &e.ctx,
        "http://127.0.0.1:9/hook",
        vec![],
    )
    .await
    .unwrap();
}

async fn mock_server(status: u16) -> (u16, tokio::sync::oneshot::Receiver<(String, String)>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf: Vec<u8> = vec![];
        let mut chunk = [0u8; 4096];
        let (head, body) = loop {
            let n = sock.read(&mut chunk).await.unwrap();
            buf.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&buf).to_string();
            if let Some(pos) = text.find("\r\n\r\n") {
                let head = text[..pos].to_string();
                let len = head
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                let body = text[pos + 4..].to_string();
                if body.len() >= len || n == 0 {
                    break (head, body);
                }
            }
        };
        let resp = format!("HTTP/1.1 {status} X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        sock.write_all(resp.as_bytes()).await.unwrap();
        let _ = tx.send((head, body));
    });
    (port, rx)
}

#[tokio::test]
async fn webhook_delivery_is_signed_and_emails_go_out() {
    let mut e = env(Plan::Pro).await;
    e.cfg = selfhost_cfg();
    default_program(&e).await;
    let (port, rx) = mock_server(200).await;
    let wh = webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        &format!("http://127.0.0.1:{port}/hook"),
        vec!["conversion.created".into()],
    )
    .await
    .unwrap();
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let r = record(
        &e,
        conv("WH1", 1_000_000, "budi@x.dev", Some(&a.affiliate.code)),
    )
    .await;

    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    let now = time::now();
    let rep = worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, now + 1)
        .await
        .unwrap();
    assert_eq!(rep.jobs_failed, 0, "{rep:?}");
    assert!(rep.jobs_done >= 2); // webhook + thank-you (reminder is 72h away)

    let (head, body) = rx.await.unwrap();
    assert!(
        head.to_lowercase()
            .contains("tular-event: conversion.created")
    );
    let sig = head
        .lines()
        .find_map(|l| {
            l.to_lowercase()
                .starts_with("tular-signature:")
                .then(|| l.split_once(':').unwrap().1.trim().to_string())
        })
        .unwrap();
    assert!(
        webhooks::verify_signature(&wh.secret, &sig, &body, now + 1, 60),
        "{sig} {body}"
    );
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["type"], "conversion.created");
    assert!(v["id"].as_str().unwrap().starts_with("evt_"));
    assert_eq!(v["data"]["conversion"]["order_id"], "WH1");
    assert_eq!(v["data"]["commissions"][0]["amount"], 200_000);

    let mails = mailer.take();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "budi@x.dev");
    assert_eq!(
        mails[0].subject,
        "Makasih udah beli Kelas Contoh, ini link buat ngajak teman kamu"
    );
    assert!(mails[0].text.contains("Halo budi,"));
    assert!(mails[0].text.contains(&r.share_kit.as_ref().unwrap().link));
    assert!(
        mails[0]
            .text
            .contains("Lihat hasil ajakan dan komisi kamu: http://localhost:8080/a/")
    );
    assert!(mails[0].text.contains("komisi 20%"));
    assert!(mails[0].text.contains("diskon 10%"));
    assert!(mails[0].text.ends_with("https://tular.brianarfi.com"));
}

#[tokio::test]
async fn failed_delivery_is_retried_with_backoff() {
    let mut e = env(Plan::Pro).await;
    e.cfg = selfhost_cfg();
    let (port, _rx) = mock_server(500).await;
    webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        &format!("http://127.0.0.1:{port}/h"),
        vec![],
    )
    .await
    .unwrap();
    record(&e, conv("WF1", 10_000, "x@x.dev", None)).await;
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    let now = time::now() + 1;
    let rep = worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, now)
        .await
        .unwrap();
    assert_eq!(rep.jobs_failed, 1);
    let (status, attempts, run_at, err): (String, i64, i64, Option<String>) = sqlx::query_as(
        "SELECT status, attempts, run_at, last_error FROM jobs WHERE kind = 'deliver_webhook'",
    )
    .fetch_one(&e.db.read)
    .await
    .unwrap();
    assert_eq!((status.as_str(), attempts), ("queued", 1));
    assert_eq!(run_at, now + 30);
    assert!(err.unwrap().contains("500"));
}

#[tokio::test]
async fn deleted_webhook_job_is_skipped_and_emit_filters_events() {
    let e = env(Plan::Pro).await;
    let only_refund = webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "https://93.184.216.34/a",
        vec!["conversion.refunded".into()],
    )
    .await
    .unwrap();
    let all = webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "https://93.184.216.34/b",
        vec![],
    )
    .await
    .unwrap();
    record(&e, conv("E1", 10_000, "x@x.dev", None)).await;
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT payload FROM jobs WHERE kind = 'deliver_webhook'")
            .fetch_all(&e.db.read)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.contains(&all.webhook.id));
    assert!(!rows[0].0.contains(&only_refund.webhook.id));
    webhooks::delete(&e.db, &e.ctx, &all.webhook.id)
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    let rep = worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, time::now() + 1)
        .await
        .unwrap();
    assert_eq!(rep.jobs_skipped, 1);
    assert_eq!(webhooks::list(&e.db, &e.ctx).await.unwrap().len(), 1);
}

// ----------------------------------------------------------------- templates

#[tokio::test]
async fn template_defaults_and_render_all_variables() {
    let e = env(Plan::Pro).await;
    let all = templates::list(&e.db, &e.ctx).await.unwrap();
    assert_eq!(all.len(), 5);
    assert!(all.iter().all(|t| t.is_default && t.enabled));
    let share = templates::defaults(TemplateKind::Share);
    assert_eq!(
        share.body,
        "Aku baru ikut {produk} dan beneran kepake. Pakai link ini biar kamu dapet diskon {diskon_teman}: {link}"
    );
    assert_eq!(
        templates::defaults(TemplateKind::ReminderEmail).delay_hours,
        72
    );
    assert_eq!(
        templates::defaults(TemplateKind::PayoutPaidEmail).subject,
        "Komisi {jumlah} udah dibayar"
    );
    assert_eq!(
        templates::defaults(TemplateKind::PortalLinkEmail).subject,
        "Link portal affiliate kamu di {situs}"
    );
    for k in TemplateKind::ALL {
        let t = templates::defaults(k);
        assert!(!t.body.contains('\u{2014}') && !t.body.contains('\u{2013}'));
    }

    let mut vars = Vars::new();
    for (k, v) in [
        ("nama", "Siti"),
        ("produk", "Kelas A"),
        ("situs", "Toko B"),
        ("link", "https://x/r/s/SITI1"),
        ("kode", "SITI1"),
        ("diskon_teman", "10%"),
        ("komisi", "20%"),
        ("portal", "https://x/a/tok"),
        ("sisa_slot", "7"),
        ("jumlah", "Rp1.000"),
        ("jumlah_ajak", "3"),
    ] {
        vars.insert(k.to_string(), v.to_string());
    }
    let tpl = TemplateInput {
        subject: Some(
            "{nama}|{produk}|{situs}|{kode}|{sisa_slot}|{jumlah}|{jumlah_ajak}|{belum_ada}".into(),
        ),
        body: Some("{link} {diskon_teman} {komisi} {portal} {nama} {{produk}} {".into()),
        ..Default::default()
    };
    templates::upsert(&e.db, &e.ctx, TemplateKind::ThankYouEmail, tpl)
        .await
        .unwrap();
    let r = templates::render(
        &e.db,
        &e.cfg,
        &e.ctx.site,
        &e.ctx.account,
        TemplateKind::ThankYouEmail,
        &vars,
    )
    .await
    .unwrap();
    assert_eq!(
        r.subject,
        "Siti|Kelas A|Toko B|SITI1|7|Rp1.000|3|{belum_ada}"
    );
    assert_eq!(
        r.body,
        "https://x/r/s/SITI1 10% 20% https://x/a/tok Siti {Kelas A} {"
    );
    // values are never expanded twice
    vars.insert("nama".into(), "{produk}".into());
    let r = templates::render(
        &e.db,
        &e.cfg,
        &e.ctx.site,
        &e.ctx.account,
        TemplateKind::ThankYouEmail,
        &vars,
    )
    .await
    .unwrap();
    assert!(r.body.contains("{produk} {Kelas A}"));

    // default thank-you: portal line omitted when unknown
    templates::reset(&e.db, &e.ctx, TemplateKind::ThankYouEmail)
        .await
        .unwrap();
    assert!(
        templates::list(&e.db, &e.ctx)
            .await
            .unwrap()
            .iter()
            .all(|t| t.is_default)
    );
    let mut v2 = vars.clone();
    v2.insert("nama".into(), "Siti".into());
    v2.remove("portal");
    let r = templates::render(
        &e.db,
        &e.cfg,
        &e.ctx.site,
        &e.ctx.account,
        TemplateKind::ThankYouEmail,
        &v2,
    )
    .await
    .unwrap();
    assert!(!r.body.contains("Lihat hasil"));
    assert!(!r.body.contains("{portal}"));
    assert!(!r.body.contains("\n\n\n"));
    assert!(r.body.contains(
        "Teman kamu dapet diskon 10%, kamu dapet komisi 20% tiap ada yang beli lewat link ini."
    ));
    let r = templates::render(
        &e.db,
        &e.cfg,
        &e.ctx.site,
        &e.ctx.account,
        TemplateKind::ThankYouEmail,
        &vars,
    )
    .await
    .unwrap();
    assert!(
        r.body
            .contains("Lihat hasil ajakan dan komisi kamu: https://x/a/tok")
    );

    // validation + preview
    assert!(
        templates::upsert(
            &e.db,
            &e.ctx,
            TemplateKind::Share,
            TemplateInput {
                body: Some("  ".into()),
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    assert!(
        templates::upsert(
            &e.db,
            &e.ctx,
            TemplateKind::Share,
            TemplateInput {
                delay_hours: Some(-1),
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    let p = templates::preview(
        &e.db,
        &e.cfg,
        &e.ctx,
        TemplateKind::PayoutPaidEmail,
        Some(TemplateInput {
            body: Some("Halo {nama}, {jumlah}".into()),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    assert_eq!(p.subject, "Komisi Rp150.000 udah dibayar");
    assert_eq!(p.body, "Halo Budi, Rp150.000");
}

#[tokio::test]
async fn branding_line_on_free_not_on_pro_without_branding() {
    let free = env(Plan::Free).await;
    default_program(&free).await;
    let a = new_aff(&free, "Andi", "andi@x.dev", None).await;
    assert!(a.share_kit.branding);
    assert!(a.share_kit.message.ends_with("\n\nvia tular.brianarfi.com"));
    assert!(a.share_kit.message.contains("diskon 10%"));
    assert!(
        a.share_kit
            .wa_url
            .starts_with("https://wa.me/?text=Aku%20baru%20ikut")
    );
    assert!(
        a.share_kit
            .telegram_url
            .starts_with("https://t.me/share/url?url=http%3A%2F%2Flocalhost%3A8080%2Fr%2F")
    );
    assert!(
        a.share_kit
            .x_url
            .starts_with("https://twitter.com/intent/tweet?text=")
    );
    assert_eq!(a.share_kit.commission, "20%");
    assert!(a.share_kit.link.starts_with("http://localhost:8080/r/"));
    assert_eq!(a.affiliate.link, a.share_kit.link);

    let pro = env(Plan::Pro).await;
    default_program(&pro).await;
    let site = sites::update(
        &pro.db,
        &pro.cfg,
        &pro.ctx,
        sites::SitePatch {
            branding: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ctx = SiteCtx {
        site,
        ..pro.ctx.clone()
    };
    let pro = Env { ctx, ..pro };
    let b = new_aff(&pro, "Budi", "budi@x.dev", None).await;
    assert!(!b.share_kit.branding);
    assert!(!b.share_kit.message.contains("tular.brianarfi.com"));

    let pro2 = env(Plan::Pro).await;
    default_program(&pro2).await;
    let c = new_aff(&pro2, "Cici", "cici@x.dev", None).await;
    assert!(c.share_kit.message.ends_with("via tular.brianarfi.com"));
}

#[tokio::test]
async fn share_kit_by_token_and_member_functions() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let token: String = sqlx::query_scalar("SELECT share_token FROM affiliates WHERE id = ?")
        .bind(&a.affiliate.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    let kit = affiliates::by_share_token(&e.db, &e.cfg, &e.ctx.site.id, &token)
        .await
        .unwrap();
    assert_eq!(kit.code, a.affiliate.code);
    assert!(matches!(
        affiliates::by_share_token(&e.db, &e.cfg, &e.ctx.site.id, "nope").await,
        Err(Error::NotFound)
    ));
    let kit2 = affiliates::share_kit(&e.db, &e.cfg, &e.ctx.site, &e.ctx.account, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(kit2.message, kit.message);
}

// ----------------------------------------------------- affiliates, portal, signup

#[tokio::test]
async fn affiliate_create_rules_and_portal_token_hashing() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "Andi@X.dev", None).await;
    assert_eq!(a.affiliate.email.as_deref(), Some("andi@x.dev"));
    assert!(a.affiliate.code.starts_with("ANDI"));
    assert!(a.portal_url.starts_with("http://localhost:8080/a/"));

    let create = |n: NewAffiliate| {
        let (db, cfg, secrets, ctx) = (
            e.db.clone(),
            e.cfg.clone(),
            e.secrets.clone(),
            e.ctx.clone(),
        );
        async move { affiliates::create(&db, &cfg, &secrets, &ctx, n, AffiliateSource::Manual).await }
    };
    assert!(matches!(
        create(nc("Lain", Some("andi@x.dev"), None, None, None)).await,
        Err(Error::Conflict(_))
    ));
    let p1 = create(nc(
        "Pe",
        None,
        Some("0812 3456 7001"),
        None,
        Some("pe-kustom"),
    ))
    .await
    .unwrap();
    assert_eq!(p1.affiliate.code, "PE-KUSTOM");
    assert_eq!(p1.affiliate.phone.as_deref(), Some("6281234567001"));
    assert!(matches!(
        create(nc("Pe2", None, Some("+62 812-3456-7001"), None, None)).await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        create(nc("Pe3", None, None, None, Some("PE-KUSTOM"))).await,
        Err(Error::Conflict(_))
    ));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM affiliates WHERE name = 'Pe3'")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(n, 0, "failed insert must roll back");
    assert!(matches!(
        create(nc("Q", None, None, Some("NOPE"), None)).await,
        Err(Error::Validation { .. })
    ));
    assert!(matches!(
        create(nc("Q", None, None, None, Some("a b"))).await,
        Err(Error::Validation { .. })
    ));

    // portal token only stored hashed; lookup works; rotation invalidates
    let raw = a.portal_url.rsplit('/').next().unwrap().to_string();
    let stored: String =
        sqlx::query_scalar("SELECT portal_token_hash FROM affiliates WHERE id = ?")
            .bind(&a.affiliate.id)
            .fetch_one(&e.db.read)
            .await
            .unwrap();
    assert_ne!(stored, raw);
    assert!(!stored.contains(&raw));
    let (site, aff) = affiliates::by_portal_token(&e.db, &raw).await.unwrap();
    assert_eq!(site.id, e.ctx.site.id);
    assert_eq!(aff.id, a.affiliate.id);
    assert!(aff.stats.is_some());
    assert_eq!(
        affiliates::with_base(&e.cfg, aff.clone()).link,
        a.affiliate.link
    );
    let new_url = affiliates::rotate_portal(&e.db, &e.cfg, &e.ctx, &a.affiliate.id)
        .await
        .unwrap();
    assert!(matches!(
        affiliates::by_portal_token(&e.db, &raw).await,
        Err(Error::NotFound)
    ));
    assert!(
        affiliates::by_portal_token(&e.db, new_url.rsplit('/').next().unwrap())
            .await
            .is_ok()
    );

    let got = affiliates::get(&e.db, &e.ctx, &a.affiliate.id)
        .await
        .unwrap();
    assert!(got.stats.is_some() && got.link.starts_with("/r/"));
    let upd = affiliates::update(
        &e.db,
        &e.ctx,
        &a.affiliate.id,
        AffiliatePatch {
            name: Some("Andi P".into()),
            l2_value_override: Some(Some(100)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (upd.name.as_str(), upd.l2_value_override),
        ("Andi P", Some(100))
    );
    let cleared = affiliates::update(
        &e.db,
        &e.ctx,
        &a.affiliate.id,
        AffiliatePatch {
            l2_value_override: Some(None),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(cleared.l2_value_override, None);
    assert!(matches!(
        affiliates::update(
            &e.db,
            &e.ctx,
            &a.affiliate.id,
            AffiliatePatch {
                l1_value_override: Some(Some(20_000)),
                ..Default::default()
            }
        )
        .await,
        Err(Error::Validation { .. })
    ));
}

#[tokio::test]
async fn list_paginates_filters_and_searches() {
    let e = env(Plan::Pro).await;
    for i in 0..5 {
        new_aff(&e, &format!("Orang{i}"), &format!("o{i}@x.dev"), None).await;
    }
    let p1 = affiliates::list(&e.db, &e.ctx, None, None, 2, None)
        .await
        .unwrap();
    assert_eq!(p1.data.len(), 2);
    let c = p1.next_cursor.clone().unwrap();
    let p2 = affiliates::list(&e.db, &e.ctx, None, None, 2, Some(&c))
        .await
        .unwrap();
    let p3 = affiliates::list(&e.db, &e.ctx, None, None, 2, p2.next_cursor.as_deref())
        .await
        .unwrap();
    assert_eq!((p2.data.len(), p3.data.len()), (2, 1));
    assert!(p3.next_cursor.is_none());
    let mut ids: Vec<_> = p1
        .data
        .iter()
        .chain(&p2.data)
        .chain(&p3.data)
        .map(|a| a.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5);
    assert_eq!(
        affiliates::list(&e.db, &e.ctx, None, Some("o3@x"), 10, None)
            .await
            .unwrap()
            .data
            .len(),
        1
    );
    assert_eq!(
        affiliates::list(&e.db, &e.ctx, None, Some("100%_"), 10, None)
            .await
            .unwrap()
            .data
            .len(),
        0
    );
    assert_eq!(
        affiliates::list(
            &e.db,
            &e.ctx,
            Some(AffiliateStatus::Blocked),
            None,
            10,
            None
        )
        .await
        .unwrap()
        .data
        .len(),
        0
    );
}

#[tokio::test]
async fn signup_and_portal_link_request() {
    let e = env(Plan::Pro).await;
    let slug = e.ctx.site.slug.clone();
    let signup = |name: &str, email: Option<&str>, parent: Option<&str>| {
        let (db, cfg, secrets, slug) =
            (e.db.clone(), e.cfg.clone(), e.secrets.clone(), slug.clone());
        let (name, email, parent) = (
            name.to_string(),
            email.map(str::to_string),
            parent.map(str::to_string),
        );
        async move {
            affiliates::signup(
                &db,
                &cfg,
                &secrets,
                &slug,
                &name,
                email.as_deref(),
                None,
                parent.as_deref(),
            )
            .await
        }
    };
    assert!(matches!(
        signup("Sari", Some("sari@x.dev"), None).await,
        Err(Error::NotFound)
    ));
    default_program(&e).await;
    assert!(matches!(
        signup("Sari", None, None).await,
        Err(Error::Validation { .. })
    ));
    let s = signup("Sari", Some("sari@x.dev"), None).await.unwrap();
    assert_eq!(s.affiliate.status, AffiliateStatus::Active);
    assert_eq!(s.affiliate.source, AffiliateSource::Signup);
    let s2 = signup("Tono", Some("tono@x.dev"), Some(&s.affiliate.code))
        .await
        .unwrap();
    assert_eq!(
        s2.affiliate.parent_id.as_deref(),
        Some(s.affiliate.id.as_str())
    );
    assert!(matches!(
        signup("Sari 2", Some("sari@x.dev"), None).await,
        Err(Error::Conflict(_))
    ));

    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            signup_requires_approval: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let pend = signup("Umar", Some("umar@x.dev"), None).await.unwrap();
    assert_eq!(pend.affiliate.status, AffiliateStatus::Pending);
    let r = record(
        &e,
        conv("PN1", 100_000, "b@x.dev", Some(&pend.affiliate.code)),
    )
    .await;
    assert!(r.commissions.is_empty());
    assert!(r.warnings.contains(&"affiliate_pending".to_string()));
    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            open_signup: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        signup("Vina", Some("vina@x.dev"), None).await,
        Err(Error::NotFound)
    ));

    // portal link request: always Ok, only the real affiliate gets mail
    let mailer = MemoryMailer::new();
    let old_raw = s.portal_url.rsplit('/').next().unwrap().to_string();
    affiliates::request_portal_link(&e.db, &e.cfg, &mailer, &slug, "SARI@x.dev")
        .await
        .unwrap();
    affiliates::request_portal_link(&e.db, &e.cfg, &mailer, &slug, "ghost@x.dev")
        .await
        .unwrap();
    affiliates::request_portal_link(&e.db, &e.cfg, &mailer, "no-such-site", "sari@x.dev")
        .await
        .unwrap();
    affiliates::request_portal_link(&e.db, &e.cfg, &mailer, &slug, "not an email")
        .await
        .unwrap();
    let mails = mailer.take();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "sari@x.dev");
    assert!(
        mails[0]
            .subject
            .starts_with("Link portal affiliate kamu di ")
    );
    let start = mails[0].text.find("http://localhost:8080/a/").unwrap();
    let new_raw = mails[0].text[start..]
        .split_whitespace()
        .next()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    assert!(affiliates::by_portal_token(&e.db, &new_raw).await.is_ok());
    assert!(matches!(
        affiliates::by_portal_token(&e.db, &old_raw).await,
        Err(Error::NotFound)
    ));
}

// ------------------------------------------------------------------- clicks

#[tokio::test]
async fn clicks_are_unique_per_visitor_per_day() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let site = e.ctx.site.clone();
    let track = |ip: &'static str, ua: &'static str, code: String| {
        let (db, secrets, site) = (e.db.clone(), e.secrets.clone(), site.clone());
        async move {
            clicks::track(
                &db,
                &secrets,
                &site,
                &code,
                ip,
                ua,
                ClickSource::Redirect,
                Some("https://t.co/x"),
            )
            .await
            .unwrap()
        }
    };
    let code = a.affiliate.code.clone();
    assert_eq!(
        track("1.1.1.1", "UA", code.clone()).await.as_deref(),
        Some(a.affiliate.id.as_str())
    );
    assert_eq!(
        track("1.1.1.1", "UA", code.to_lowercase()).await.as_deref(),
        Some(a.affiliate.id.as_str())
    );
    track("2.2.2.2", "UA", code.clone()).await;
    track("1.1.1.1", "Other", code.clone()).await;
    assert!(track("1.1.1.1", "UA", "NOPE".into()).await.is_none());
    let st = affiliates::stats(&e.db, &site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!((st.clicks, st.unique_clicks), (3, 3));
    affiliates::update(
        &e.db,
        &e.ctx,
        &a.affiliate.id,
        AffiliatePatch {
            status: Some(AffiliateStatus::Blocked),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(track("9.9.9.9", "UA", code.clone()).await.is_none());
    let other = other_site(&e, Plan::Pro).await;
    assert!(
        clicks::track(
            &e.db,
            &e.secrets,
            &other.site,
            &code,
            "1.1.1.1",
            "UA",
            ClickSource::Widget,
            None
        )
        .await
        .unwrap()
        .is_none()
    );
}

// ------------------------------------------------------------- stats + promo

#[tokio::test]
async fn overview_numbers() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    for ip in ["1.1.1.1", "2.2.2.2"] {
        clicks::track(
            &e.db,
            &e.secrets,
            &e.ctx.site,
            &a.affiliate.code,
            ip,
            "UA",
            ClickSource::Redirect,
            None,
        )
        .await
        .unwrap();
    }
    record(
        &e,
        conv("V1", 1_000_000, "b@x.dev", Some(&a.affiliate.code)),
    )
    .await;
    let mut disc = conv("V2", 90_000, "c@x.dev", None);
    disc.subtotal = Some(100_000);
    record(&e, disc).await;
    let r3 = record(&e, conv("V3", 50_000, "d@x.dev", None)).await;
    conversions::refund(&e.db, &e.ctx, &r3.conversion.id)
        .await
        .unwrap();
    let now = time::now();
    let o = stats::overview(&e.db, &e.ctx, now - 2 * DAY, now + 60)
        .await
        .unwrap();
    assert_eq!(
        (o.orders, o.revenue, o.discount_total),
        (2, 1_090_000, 10_000)
    );
    assert_eq!((o.clicks, o.unique_clicks), (2, 2));
    assert_eq!(o.conversion_rate_bp, 10_000);
    assert_eq!(o.commissions_pending, 200_000);
    assert_eq!(o.top_affiliates.len(), 1);
    assert_eq!(o.top_affiliates[0].code, a.affiliate.code);
    assert_eq!(
        (
            o.top_affiliates[0].orders,
            o.top_affiliates[0].revenue,
            o.top_affiliates[0].commission
        ),
        (1, 1_000_000, 200_000)
    );
    let today = o.daily.last().unwrap();
    assert_eq!(
        (today.orders, today.revenue, today.clicks),
        (2, 1_090_000, 2)
    );
    assert!(o.daily.len() >= 3);
    let o = stats::overview(&e.db, &e.ctx, now - 10 * DAY, now - 9 * DAY)
        .await
        .unwrap();
    assert_eq!((o.orders, o.revenue, o.conversion_rate_bp), (0, 0, 0));
}

#[tokio::test]
async fn promo_code_and_quote_paths_with_refund_release() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let promo = promos::create(
        &e.db,
        &e.cfg,
        &e.ctx,
        NewPromo {
            name: "Komunitas".into(),
            kind: PromoKind::Code,
            discount_type: DiscountType::Percent,
            value: 1000,
            max_discount: None,
            min_subtotal: None,
            starts_at: None,
            ends_at: None,
            slots_total: Some(5),
            per_customer_limit: None,
            product_skus: None,
            stackable: None,
            priority: None,
            code: Some("KOMUNITAS10".into()),
        },
    )
    .await
    .unwrap();

    // promo code without a quote: evaluated and consumed; attribution via ref
    let mut c1 = conv("PC1", 90_000, "b@x.dev", Some("komunitas10"));
    c1.subtotal = Some(100_000);
    c1.r#ref = Some(a.affiliate.code.clone());
    let r1 = record(&e, c1).await;
    assert_eq!(r1.conversion.code.as_deref(), Some("KOMUNITAS10"));
    assert_eq!(
        r1.conversion.affiliate_id.as_deref(),
        Some(a.affiliate.id.as_str()),
        "{:?}",
        r1.warnings
    );
    assert_eq!(r1.commissions[0].amount, 18_000);
    assert_eq!(
        promos::slots(&e.db, &e.ctx, &promo.id)
            .await
            .unwrap()
            .slots_used,
        1
    );
    conversions::refund(&e.db, &e.ctx, &r1.conversion.id)
        .await
        .unwrap();
    assert_eq!(
        promos::slots(&e.db, &e.ctx, &promo.id)
            .await
            .unwrap()
            .slots_used,
        0
    );

    // quote path: reserve with the affiliate code, then record with quote_id
    let q = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        QuoteInput {
            subtotal: Some(200_000),
            code: Some(a.affiliate.code.clone()),
            checkout_ref: Some("co-1".into()),
            customer: Some(CustomerInput {
                email: Some("z@x.dev".into()),
                phone: None,
                name: None,
            }),
            ..Default::default()
        },
        QuoteMode::Reserve,
    )
    .await
    .unwrap();
    let qid = q.quote_id.clone().unwrap();
    assert_eq!(q.total, 180_000);
    let mut c2 = conv("PC2", q.total, "z@x.dev", None);
    c2.quote_id = Some(qid.clone());
    c2.product_name = None;
    let r2 = record(&e, c2).await;
    assert_eq!(r2.conversion.quote_id.as_deref(), Some(qid.as_str()));
    assert_eq!(
        r2.conversion.affiliate_id.as_deref(),
        Some(a.affiliate.id.as_str())
    );
    assert_eq!(
        (r2.conversion.subtotal, r2.conversion.discount_total),
        (200_000, 20_000)
    );
    assert_eq!(r2.commissions[0].amount, 36_000);
    assert_eq!(r2.conversion.product_name, "Order");
    // committing the same quote twice conflicts and leaves nothing behind
    let mut c3 = conv("PC3", 180_000, "z2@x.dev", None);
    c3.quote_id = Some(qid);
    assert!(matches!(
        conversions::record(&e.db, &e.cfg, &e.secrets, &e.ctx, c3, ConversionSource::Api).await,
        Err(Error::Conflict(_))
    ));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversions WHERE order_id = 'PC3'")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

// -------------------------------------------------------------------- worker

#[tokio::test]
async fn reminder_job_sends_mail_and_emits_webhook_and_skips_refunded() {
    let mut e = env(Plan::Pro).await;
    e.cfg = selfhost_cfg();
    default_program(&e).await;
    webhooks::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "http://127.0.0.1:9/hook",
        vec!["reminder.due".into()],
    )
    .await
    .unwrap();
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let r = record(
        &e,
        conv("RM1", 1_000_000, "budi@x.dev", Some(&a.affiliate.code)),
    )
    .await;
    let kit = r.share_kit.clone().unwrap();
    record(&e, conv("RM2", 100_000, "cici@x.dev", Some(&kit.code))).await;
    let r_ref = record(
        &e,
        conv("RM3", 100_000, "dedi@x.dev", Some(&a.affiliate.code)),
    )
    .await;
    conversions::refund(&e.db, &e.ctx, &r_ref.conversion.id)
        .await
        .unwrap();

    let mailer = MemoryMailer::new();
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(300))
        .build()
        .unwrap();
    let t0 = time::now();
    worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, t0 + 10)
        .await
        .unwrap();
    let first = mailer.take();
    assert!(
        first
            .iter()
            .all(|m| m.subject.starts_with("Makasih udah beli")),
        "{first:?}"
    );
    assert_eq!(first.len(), 3);
    let t1 = t0 + 73 * 3600;
    let rep = worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, t1)
        .await
        .unwrap();
    assert_eq!(rep.jobs_skipped, 1, "refunded conversion skipped: {rep:?}");
    worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, t1 + 1)
        .await
        .unwrap();
    let mails = mailer.take();
    let for_budi = mails.iter().find(|m| m.to == "budi@x.dev").unwrap();
    assert_eq!(for_budi.subject, "Ada teman yang butuh Kelas Contoh juga?");
    assert!(
        for_budi.text.contains("udah 1 orang yang kamu ajak"),
        "{}",
        for_budi.text
    );
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE kind = 'deliver_webhook' AND payload LIKE '%reminder.due%'",
    )
    .fetch_one(&e.db.read)
    .await
    .unwrap();
    assert_eq!(n, 2);
}

#[tokio::test]
async fn email_quota_skips_and_disabled_template_is_not_queued() {
    let e = env(Plan::Free).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    let now = time::now();
    for _ in 0..300 {
        sqlx::query(
            "INSERT INTO jobs (kind, site_id, payload, run_at, status, created_at, finished_at) VALUES ('send_email', ?, '{}', ?, 'done', ?, ?)",
        )
        .bind(&e.ctx.site.id)
        .bind(now)
        .bind(now)
        .bind(now)
        .execute(&e.db.write)
        .await
        .unwrap();
    }
    record(&e, conv("Q1", 100_000, "b@x.dev", Some(&a.affiliate.code))).await;
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    let rep = worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, now + 5)
        .await
        .unwrap();
    assert_eq!(rep.jobs_skipped, 1);
    assert!(mailer.take().is_empty());
    let reason: Option<String> =
        sqlx::query_scalar("SELECT last_error FROM jobs WHERE status = 'skipped'")
            .fetch_one(&e.db.read)
            .await
            .unwrap();
    assert!(reason.unwrap().contains("quota"));

    let e2 = env(Plan::Pro).await;
    default_program(&e2).await;
    templates::upsert(
        &e2.db,
        &e2.ctx,
        TemplateKind::ThankYouEmail,
        TemplateInput {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    record(&e2, conv("Q1", 100_000, "b@x.dev", None)).await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = 'send_email'")
        .fetch_one(&e2.db.read)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn tick_runs_periodic_tasks() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    record(&e, conv("T1", 100_000, "b@x.dev", Some(&a.affiliate.code))).await;
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    let rep = worker::tick(
        &e.db,
        &e.cfg,
        &e.secrets,
        &mailer,
        &http,
        time::now() + 15 * DAY,
    )
    .await
    .unwrap();
    assert_eq!(rep.commissions_approved, 1);
    assert!(rep.jobs_done >= 1);
    sqlx::query(
        "INSERT INTO jobs (kind, site_id, payload, run_at, status, locked_until, created_at) VALUES ('noop', NULL, '{}', 0, 'running', 10, 0)",
    )
    .execute(&e.db.write)
    .await
    .unwrap();
    let rep = worker::tick(
        &e.db,
        &e.cfg,
        &e.secrets,
        &mailer,
        &http,
        time::now() + 16 * DAY,
    )
    .await
    .unwrap();
    assert_eq!(rep.jobs_requeued, 1);
    assert_eq!(rep.jobs_skipped, 1); // unknown kind
}

// ---------------------------------------------------------- tenant isolation

#[tokio::test]
async fn tenant_isolation() {
    let a = env(Plan::Pro).await;
    default_program(&a).await;
    let b_ctx = other_site(&a, Plan::Pro).await;
    let b = Env {
        ctx: b_ctx,
        db: a.db.clone(),
        _dir: tempfile::tempdir().unwrap(),
        cfg: a.cfg.clone(),
        secrets: a.secrets.clone(),
    };
    program::upsert(&b.db, &b.ctx, ProgramInput::default())
        .await
        .unwrap();

    let aff = new_aff(&a, "Andi", "andi@x.dev", None).await;
    let r = record(
        &a,
        conv("ISO1", 100_000, "buyer@x.dev", Some(&aff.affiliate.code)),
    )
    .await;
    affiliates::set_payout_details(
        &a.db,
        &a.secrets,
        &a.ctx.site.id,
        &aff.affiliate.id,
        details(),
    )
    .await
    .unwrap();
    record(
        &a,
        conv("ISO2", 500_000, "buyer2@x.dev", Some(&aff.affiliate.code)),
    )
    .await;
    commissions::approve_due(&a.db, time::now() + 40 * DAY)
        .await
        .unwrap();
    let payout = payouts::request(&a.db, &a.cfg, &a.secrets, &a.ctx.site.id, &aff.affiliate.id)
        .await
        .unwrap();
    let wh = webhooks::create(
        &a.db,
        &a.cfg,
        &a.secrets,
        &a.ctx,
        "https://93.184.216.34/h",
        vec![],
    )
    .await
    .unwrap();
    templates::upsert(
        &a.db,
        &a.ctx,
        TemplateKind::Share,
        TemplateInput {
            body: Some("RAHASIA {link}".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let nf = |e: Result<_, Error>| matches!(e, Err(Error::NotFound));
    assert!(nf(affiliates::get(&b.db, &b.ctx, &aff.affiliate.id)
        .await
        .map(|_| ())));
    assert!(nf(affiliates::update(
        &b.db,
        &b.ctx,
        &aff.affiliate.id,
        AffiliatePatch {
            name: Some("x".into()),
            ..Default::default()
        }
    )
    .await
    .map(|_| ())));
    assert!(nf(affiliates::rotate_portal(
        &b.db,
        &b.cfg,
        &b.ctx,
        &aff.affiliate.id
    )
    .await
    .map(|_| ())));
    assert!(
        affiliates::list(&b.db, &b.ctx, None, None, 50, None)
            .await
            .unwrap()
            .data
            .is_empty()
    );
    assert!(nf(affiliates::set_payout_details(
        &b.db,
        &b.secrets,
        &b.ctx.site.id,
        &aff.affiliate.id,
        details()
    )
    .await));
    assert!(nf(affiliates::by_share_token(
        &b.db,
        &b.cfg,
        &b.ctx.site.id,
        "x"
    )
    .await
    .map(|_| ())));
    assert!(nf(conversions::get(&b.db, &b.ctx, &r.conversion.id)
        .await
        .map(|_| ())));
    assert!(nf(conversions::refund(&b.db, &b.ctx, &r.conversion.id)
        .await
        .map(|_| ())));
    assert!(
        conversions::list(&b.db, &b.ctx, None, None, 50, None)
            .await
            .unwrap()
            .data
            .is_empty()
    );
    assert!(
        commissions::list(&b.db, &b.ctx, CommissionFilter::default(), 50, None)
            .await
            .unwrap()
            .data
            .is_empty()
    );
    assert!(nf(payouts::mark_paid(&b.db, &b.ctx, &payout.id, "x")
        .await
        .map(|_| ())));
    assert!(nf(payouts::reject(&b.db, &b.ctx, &payout.id, "x")
        .await
        .map(|_| ())));
    assert!(
        payouts::list(&b.db, &b.ctx, None, 50, None)
            .await
            .unwrap()
            .data
            .is_empty()
    );
    assert!(nf(payouts::request(
        &b.db,
        &b.cfg,
        &b.secrets,
        &b.ctx.site.id,
        &aff.affiliate.id
    )
    .await
    .map(|_| ())));
    assert!(webhooks::list(&b.db, &b.ctx).await.unwrap().is_empty());
    assert!(nf(webhooks::delete(&b.db, &b.ctx, &wh.webhook.id).await));
    assert!(nf(webhooks::secret(
        &b.db,
        &b.secrets,
        &b.ctx,
        &wh.webhook.id
    )
    .await
    .map(|_| ())));
    assert!(
        templates::list(&b.db, &b.ctx)
            .await
            .unwrap()
            .iter()
            .all(|t| t.is_default)
    );
    assert_eq!(
        stats::overview(&b.db, &b.ctx, 0, time::now() + 60)
            .await
            .unwrap()
            .orders,
        0
    );

    // A's affiliate code does not attribute on site B, and the same order_id is independent
    let rb = record(
        &b,
        conv("ISO1", 100_000, "buyer@x.dev", Some(&aff.affiliate.code)),
    )
    .await;
    assert!(rb.created);
    assert!(rb.conversion.affiliate_id.is_none());
    assert!(rb.commissions.is_empty());
    assert!(rb.warnings.contains(&"code_not_found".to_string()));

    // site A is untouched
    assert_eq!(
        conversions::get(&a.db, &a.ctx, &r.conversion.id)
            .await
            .unwrap()
            .order_id,
        "ISO1"
    );
    assert_eq!(webhooks::list(&a.db, &a.ctx).await.unwrap().len(), 1);
    assert!(
        templates::list(&a.db, &a.ctx)
            .await
            .unwrap()
            .iter()
            .any(|t| !t.is_default && t.body.starts_with("RAHASIA"))
    );
    assert_eq!(
        payouts::get_with_destination(&a.db, &a.secrets, &a.ctx, &payout.id)
            .await
            .unwrap()
            .status,
        PayoutStatus::Requested
    );
}

// ----------------------------------------------------- email cap and undeliverable domains

async fn skipped_reasons(e: &Env) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT last_error FROM jobs WHERE kind = 'send_email' AND status = 'skipped' ORDER BY id",
    )
    .fetch_all(&e.db.read)
    .await
    .unwrap()
}

#[tokio::test]
async fn daily_cap_skips_emails_beyond_the_cap() {
    let mut e = env(Plan::Pro).await;
    e.cfg.email_daily_cap = Some(2);
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    for i in 0..4 {
        record(
            &e,
            conv(
                &format!("CAP{i}"),
                100_000,
                &format!("b{i}@x.dev"),
                Some(&a.affiliate.code),
            ),
        )
        .await;
    }
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, time::now() + 1)
        .await
        .unwrap();
    assert_eq!(mailer.take().len(), 2, "cap of 2 per UTC day");
    let reasons = skipped_reasons(&e).await;
    assert_eq!(reasons.len(), 2);
    assert!(reasons.iter().all(|r| r == "daily_cap"), "{reasons:?}");

    // no cap: everything goes out
    let mut e2 = env(Plan::Pro).await;
    e2.cfg.email_daily_cap = None;
    default_program(&e2).await;
    let a2 = new_aff(&e2, "Andi", "andi@x.dev", None).await;
    for i in 0..4 {
        record(
            &e2,
            conv(
                &format!("NC{i}"),
                100_000,
                &format!("b{i}@x.dev"),
                Some(&a2.affiliate.code),
            ),
        )
        .await;
    }
    let mailer2 = MemoryMailer::new();
    worker::process_jobs(
        &e2.db,
        &e2.cfg,
        &e2.secrets,
        &mailer2,
        &http,
        time::now() + 1,
    )
    .await
    .unwrap();
    assert_eq!(mailer2.take().len(), 4);
}

#[tokio::test]
async fn reminder_is_skipped_when_cap_reached() {
    let mut e = env(Plan::Pro).await;
    e.cfg.email_daily_cap = Some(0);
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    record(&e, conv("RC1", 100_000, "b@x.dev", Some(&a.affiliate.code))).await;
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    // far enough ahead that the 72 h reminder is due too
    worker::process_jobs(
        &e.db,
        &e.cfg,
        &e.secrets,
        &mailer,
        &http,
        time::now() + 4 * 86_400,
    )
    .await
    .unwrap();
    assert!(mailer.take().is_empty());
    let reasons: Vec<String> = sqlx::query_scalar(
        "SELECT last_error FROM jobs WHERE kind = 'reminder' AND status = 'skipped'",
    )
    .fetch_all(&e.db.read)
    .await
    .unwrap();
    assert_eq!(reasons, vec!["daily_cap".to_string()]);
}

#[tokio::test]
async fn undeliverable_domains_are_never_mailed() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.dev", None).await;
    for (i, mail) in [
        "b@demo.invalid",
        "b@x.test",
        "b@foo.example",
        "b@example.com",
        "b@example.org",
        "b@x.localhost",
    ]
    .iter()
    .enumerate()
    {
        record(
            &e,
            conv(&format!("UD{i}"), 100_000, mail, Some(&a.affiliate.code)),
        )
        .await;
    }
    let mailer = MemoryMailer::new();
    let http = reqwest::Client::new();
    worker::process_jobs(&e.db, &e.cfg, &e.secrets, &mailer, &http, time::now() + 1)
        .await
        .unwrap();
    assert!(mailer.take().is_empty());
    let reasons = skipped_reasons(&e).await;
    assert_eq!(reasons.len(), 6);
    assert!(
        reasons.iter().all(|r| r == "undeliverable_domain"),
        "{reasons:?}"
    );
}
