mod common;
use common::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tular_core::{
    Plan,
    config::Mode,
    mail::{Mailer, MemoryMailer, SiteMailers},
    sites, time,
};
use tular_referral::*;

struct Seam {
    mailers: SiteMailers,
    own: Arc<MemoryMailer>,
    builds: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

fn seam() -> Seam {
    let own = Arc::new(MemoryMailer::new());
    let builds = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (o, b, s) = (own.clone(), builds.clone(), seen.clone());
    let mailers = SiteMailers::with_factory(Box::new(move |url, from| {
        b.fetch_add(1, Ordering::SeqCst);
        s.lock().unwrap().push((url.to_string(), from.to_string()));
        Ok(o.clone() as Arc<dyn Mailer>)
    }));
    Seam {
        mailers,
        own,
        builds,
        seen,
    }
}

async fn set_own_smtp(e: &Env) {
    sites::set_smtp(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "smtps://hello%40shop.com:pw-1@8.8.8.8:465",
        Some("Shop <hello@shop.com>"),
    )
    .await
    .unwrap();
}

async fn five_conversions(e: &Env, tag: &str) {
    default_program(e).await;
    let a = new_aff(e, "Andi", "andi@x.dev", None).await;
    for i in 0..3 {
        record(
            e,
            conv(
                &format!("{tag}{i}"),
                100_000,
                &format!("b{i}@x.dev"),
                Some(&a.affiliate.code),
            ),
        )
        .await;
    }
}

async fn skipped(e: &Env) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT last_error FROM jobs WHERE kind = 'send_email' AND status = 'skipped' ORDER BY id",
    )
    .fetch_all(&e.db.read)
    .await
    .unwrap()
}

#[tokio::test]
async fn own_smtp_bypasses_daily_cap_and_is_not_counted() {
    let mut e = env(Plan::Pro).await;
    e.cfg.email_daily_cap = Some(0);
    set_own_smtp(&e).await;
    five_conversions(&e, "OWN").await;
    let global = MemoryMailer::new();
    let s = seam();
    let http = reqwest::Client::new();
    let rep = worker::tick_with(
        &e.db,
        &e.cfg,
        &e.secrets,
        &global,
        &s.mailers,
        &http,
        time::now() + 1,
    )
    .await
    .unwrap();
    assert!(rep.jobs_done > 0);
    assert!(global.take().is_empty(), "nothing through Tular's mailer");
    let sent = s.own.take();
    assert!(sent.len() >= 3, "{}", sent.len());
    assert!(skipped(&e).await.is_empty());
    // One transport for the site, built from the decrypted URL and the From header.
    assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    let seen = s.seen.lock().unwrap().clone();
    assert_eq!(seen[0].0, "smtps://hello%40shop.com:pw-1@8.8.8.8:465");
    assert_eq!(seen[0].1, "Shop <hello@shop.com>");
    // Not counted toward the monthly quota.
    let u = tular_core::limits::usage(&e.db, &e.ctx.account)
        .await
        .unwrap();
    assert_eq!(u.emails_this_month, 0);
}

#[tokio::test]
async fn own_smtp_bypasses_monthly_quota_but_tular_mailer_does_not() {
    // Free plan: 100 emails per month through Tular's server.
    let e = env(Plan::Free).await;
    let mut conn = e.db.write.acquire().await.unwrap();
    for _ in 0..100 {
        let id = tular_core::jobs::enqueue(
            &mut conn,
            "send_email",
            Some(&e.ctx.site.id),
            serde_json::json!({}),
            0,
        )
        .await
        .unwrap();
        sqlx::query("UPDATE jobs SET status = 'done', finished_at = ? WHERE id = ?")
            .bind(time::now())
            .bind(id)
            .execute(&mut *conn)
            .await
            .unwrap();
    }
    drop(conn);
    five_conversions(&e, "Q").await;
    let http = reqwest::Client::new();

    // Through Tular: skipped.
    let global = MemoryMailer::new();
    worker::process_jobs(&e.db, &e.cfg, &e.secrets, &global, &http, time::now() + 1)
        .await
        .unwrap();
    assert!(global.take().is_empty());
    assert!(
        skipped(&e)
            .await
            .iter()
            .all(|r| r == "email quota exceeded"),
        "{:?}",
        skipped(&e).await
    );
    assert!(!skipped(&e).await.is_empty());

    // Own SMTP: the same account sends again.
    set_own_smtp(&e).await;
    let s = seam();
    five_conversions_more(&e).await;
    worker::process_jobs_with(
        &e.db,
        &e.cfg,
        &e.secrets,
        &global,
        &s.mailers,
        &http,
        time::now() + 1,
    )
    .await
    .unwrap();
    assert!(!s.own.take().is_empty());
}

async fn five_conversions_more(e: &Env) {
    let a = new_aff(e, "Budi", "budi@x.dev", None).await;
    record(
        e,
        conv("MORE1", 100_000, "m1@x.dev", Some(&a.affiliate.code)),
    )
    .await;
}

#[tokio::test]
async fn transport_is_cached_per_site_and_invalidated_on_change() {
    let e = env(Plan::Pro).await;
    let s = seam();
    set_own_smtp(&e).await;
    five_conversions(&e, "C").await;
    let global = MemoryMailer::new();
    let http = reqwest::Client::new();
    let run = |n: i64| {
        worker::process_jobs_with(
            &e.db,
            &e.cfg,
            &e.secrets,
            &global,
            &s.mailers,
            &http,
            time::now() + n,
        )
    };
    run(1).await.unwrap();
    assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    // More mail, same settings: still one transport.
    let a = new_aff(&e, "Cici", "cici@x.dev", None).await;
    record(&e, conv("C-X", 100_000, "x@x.dev", Some(&a.affiliate.code))).await;
    run(2).await.unwrap();
    assert_eq!(s.builds.load(Ordering::SeqCst), 1);
    // Settings change: the next send builds a new transport.
    sites::set_smtp(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        "smtps://hello%40shop.com:pw-2@8.8.8.8:465",
        Some("Shop <hello@shop.com>"),
    )
    .await
    .unwrap();
    record(&e, conv("C-Y", 100_000, "y@x.dev", Some(&a.affiliate.code))).await;
    run(3).await.unwrap();
    assert_eq!(s.builds.load(Ordering::SeqCst), 2);
    assert!(s.seen.lock().unwrap()[1].0.contains("pw-2"));
}

#[tokio::test]
async fn hosted_worker_refuses_a_private_smtp_host_at_send_time() {
    // Stored while selfhost (loopback allowed), then the server runs hosted: the guard runs again.
    let mut e = env(Plan::Pro).await;
    let mut selfhost = e.cfg.clone();
    selfhost.mode = Mode::Selfhost;
    sites::set_smtp(
        &e.db,
        &selfhost,
        &e.secrets,
        &e.ctx,
        "smtps://hello%40shop.com:pw@127.0.0.1:465",
        Some("Shop <hello@shop.com>"),
    )
    .await
    .unwrap();
    e.cfg.mode = Mode::Hosted;
    five_conversions(&e, "SSRF").await;
    let global = MemoryMailer::new();
    let s = seam();
    let http = reqwest::Client::new();
    worker::process_jobs_with(
        &e.db,
        &e.cfg,
        &e.secrets,
        &global,
        &s.mailers,
        &http,
        time::now() + 1,
    )
    .await
    .unwrap();
    assert!(global.take().is_empty() && s.own.take().is_empty());
    assert_eq!(s.builds.load(Ordering::SeqCst), 0, "never connected");
    let reasons = skipped(&e).await;
    assert!(!reasons.is_empty());
    assert!(
        reasons.iter().all(|r| r == "smtp host blocked"),
        "{reasons:?}"
    );
}
