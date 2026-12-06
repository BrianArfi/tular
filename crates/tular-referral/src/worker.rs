use crate::{
    affiliates, program,
    templates::{self, load_template, render_template},
    types::*,
    util::{load_account, load_site},
    webhooks,
};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tular_core::{
    Config, Db, Error, Result, Secrets,
    jobs::{self, Job},
    limits::{self, LimitKind},
    mail::{self, Email, Mailer, SiteMailers},
    netguard, sites, time,
};

const BATCH: i64 = 50;
const JOB_EVERY: Duration = Duration::from_secs(2);
const PERIODIC_EVERY_SECS: i64 = 60;

enum Outcome {
    Done,
    /// Email sent through the site's own SMTP: not counted by the quota or the daily cap.
    DoneOwnSmtp,
    Skip(String),
}

fn http_client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| tracing::error!("cannot build http client for the worker: {e}"))
        .ok()
}

/// Background loop: jobs every 2 s, periodic tasks every 60 s.
pub async fn run(
    db: Db,
    cfg: Arc<Config>,
    secrets: Arc<Secrets>,
    mailer: Arc<dyn Mailer>,
    shutdown: CancellationToken,
) {
    let Some(http) = http_client() else {
        return;
    };
    let mut last_periodic = 0i64;
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(JOB_EVERY) => {}
        }
        let now = time::now();
        if now - last_periodic >= PERIODIC_EVERY_SECS {
            last_periodic = now;
            if let Err(e) = periodic(&db, now).await {
                tracing::error!("periodic worker tasks failed: {e}");
            }
        }
        if let Err(e) = process_jobs(&db, &cfg, &secrets, mailer.as_ref(), &http, now).await {
            tracing::error!("job pass failed: {e}");
        }
    }
}

/// One testable pass: periodic tasks (`commissions::approve_due`,
/// `pricing::release_expired`, `jobs::requeue_stale`) then due jobs.
pub async fn tick(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    http: &reqwest::Client,
    now: i64,
) -> Result<TickReport> {
    tick_with(db, cfg, secrets, mailer, SiteMailers::global(), http, now).await
}

/// [`tick`] with an explicit per-site mailer registry (the test seam for own-SMTP sites).
pub async fn tick_with(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    site_mailers: &SiteMailers,
    http: &reqwest::Client,
    now: i64,
) -> Result<TickReport> {
    let p = periodic(db, now).await?;
    let mut rep = process_jobs_with(db, cfg, secrets, mailer, site_mailers, http, now).await?;
    rep.commissions_approved = p.commissions_approved;
    rep.quotes_released = p.quotes_released;
    rep.jobs_requeued = p.jobs_requeued;
    Ok(rep)
}

/// Approve due commissions, release expired holds, requeue stale jobs.
pub async fn periodic(db: &Db, now: i64) -> Result<TickReport> {
    Ok(TickReport {
        jobs_requeued: jobs::requeue_stale(db, now).await?,
        commissions_approved: crate::commissions::approve_due(db, now).await?,
        quotes_released: tular_promo::pricing::release_expired(db, now).await?,
        ..Default::default()
    })
}

/// Claim and run due jobs (one batch).
pub async fn process_jobs(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    http: &reqwest::Client,
    now: i64,
) -> Result<TickReport> {
    process_jobs_with(db, cfg, secrets, mailer, SiteMailers::global(), http, now).await
}

/// [`process_jobs`] with an explicit per-site mailer registry.
pub async fn process_jobs_with(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    site_mailers: &SiteMailers,
    http: &reqwest::Client,
    now: i64,
) -> Result<TickReport> {
    let mut rep = TickReport::default();
    for job in jobs::claim_due(db, now, BATCH).await? {
        match handle(db, cfg, secrets, mailer, site_mailers, http, &job, now).await {
            Ok(Outcome::Done) => {
                jobs::complete(db, job.id).await?;
                rep.jobs_done += 1;
            }
            Ok(Outcome::DoneOwnSmtp) => {
                jobs::complete_via(db, job.id, true).await?;
                rep.jobs_done += 1;
            }
            Ok(Outcome::Skip(reason)) => {
                jobs::skip(db, job.id, &reason).await?;
                rep.jobs_skipped += 1;
            }
            Err(e) => {
                tracing::warn!(job = job.id, kind = %job.kind, "job failed: {e}");
                jobs::fail(db, job.id, &e.to_string(), now).await?;
                rep.jobs_failed += 1;
            }
        }
    }
    Ok(rep)
}

#[allow(clippy::too_many_arguments)] // worker context: db, config, secrets, mailers, job and clock
async fn handle(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    site_mailers: &SiteMailers,
    http: &reqwest::Client,
    job: &Job,
    now: i64,
) -> Result<Outcome> {
    match job.kind.as_str() {
        "send_email" => send_email(db, cfg, secrets, mailer, site_mailers, job, now).await,
        "reminder" => reminder(db, cfg, job, now).await,
        "deliver_webhook" => deliver_webhook(db, cfg, secrets, http, job, now).await,
        other => Ok(Outcome::Skip(format!("unknown job kind {other}"))),
    }
}

fn bad_payload(what: &str) -> Error {
    Error::Internal(anyhow::anyhow!("bad job payload: {what}"))
}

fn str_field<'a>(p: &'a serde_json::Value, k: &str) -> Result<&'a str> {
    p.get(k)
        .and_then(|v| v.as_str())
        .ok_or_else(|| bad_payload(k))
}

/// Has the worker already sent `TULAR_EMAIL_DAILY_CAP` emails today (UTC, all sites)?
/// Only `send_email` jobs count; login emails never go through the queue.
async fn daily_cap_reached(db: &Db, cfg: &Config, now: i64) -> Result<bool> {
    let Some(cap) = cfg.email_daily_cap else {
        return Ok(false);
    };
    let day_start = now - now.rem_euclid(86_400);
    let (sent,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM jobs WHERE kind = 'send_email' AND status = 'done' AND via_own_smtp = 0 AND finished_at >= ?",
    )
    .bind(day_start)
    .fetch_one(&db.read)
    .await?;
    Ok(sent >= cap)
}

async fn send_email(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    site_mailers: &SiteMailers,
    job: &Job,
    now: i64,
) -> Result<Outcome> {
    let p = &job.payload;
    let to = str_field(p, "to")?;
    if mail::is_undeliverable(to) {
        return Ok(Outcome::Skip("undeliverable_domain".into()));
    }
    let kind: TemplateKind =
        serde_json::from_value(serde_json::Value::String(str_field(p, "kind")?.to_string()))
            .map_err(|_| bad_payload("kind"))?;
    let site_id = str_field(p, "site_id")?;
    let vars: Vars = p
        .get("vars")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    let Ok(site) = load_site(&db.read, site_id).await else {
        return Ok(Outcome::Skip("site not found".into()));
    };
    let account = load_account(&db.read, &site.account_id).await?;
    // Own SMTP: unlimited, not counted, and not subject to the daily cap.
    let own = site.has_smtp();
    if !own {
        if daily_cap_reached(db, cfg, now).await? {
            return Ok(Outcome::Skip("daily_cap".into()));
        }
        match limits::check(db, cfg, &account, LimitKind::EmailsThisMonth).await {
            Ok(()) => {}
            Err(Error::LimitExceeded { .. }) => {
                return Ok(Outcome::Skip("email quota exceeded".into()));
            }
            Err(e) => return Err(e),
        }
    }
    let tpl = load_template(&db.read, &site.id, kind).await?;
    if !tpl.enabled {
        return Ok(Outcome::Skip("template disabled".into()));
    }
    let r = render_template(&tpl, &vars, false);
    let mut text = r.body;
    if limits::branding_on(cfg, &account, &site) {
        text.push_str(templates::email_footer(site.locale));
    }
    let email = Email {
        to: to.to_string(),
        subject: r.subject,
        text,
    };
    if !own {
        mailer.send(email).await?;
        return Ok(Outcome::Done);
    }
    let Some(url) = sites::smtp_url(secrets, &site)? else {
        return Err(Error::Internal(anyhow::anyhow!("own smtp url is empty")));
    };
    let parsed = mail::parse_smtp_url(&url)?;
    let from = mail::resolve_from(&parsed, site.mail_from.as_deref())?;
    if let Err(e) = netguard::check_host(
        cfg,
        parsed.host_str().unwrap_or_default(),
        parsed.port().unwrap_or(0),
    )
    .await
    {
        return match e {
            Error::Validation { code, .. } if code == "blocked_destination" => {
                Ok(Outcome::Skip("smtp host blocked".into()))
            }
            other => Err(other),
        };
    }
    let fingerprint = format!("{}|{}", site.smtp_url_enc.as_deref().unwrap_or(""), from);
    let own_mailer = site_mailers.get(&site.id, &fingerprint, &url, &from)?;
    own_mailer.send(email).await.map_err(|e| {
        Error::Internal(anyhow::anyhow!(
            "{}",
            mail::redact_smtp(&format!("{e:#}"), &parsed)
        ))
    })?;
    Ok(Outcome::DoneOwnSmtp)
}

async fn reminder(db: &Db, cfg: &Config, job: &Job, now: i64) -> Result<Outcome> {
    let p = &job.payload;
    let conversion_id = str_field(p, "conversion_id")?;
    let site_id = str_field(p, "site_id")?;
    let Ok(site) = load_site(&db.read, site_id).await else {
        return Ok(Outcome::Skip("site not found".into()));
    };
    if !site.has_smtp() && daily_cap_reached(db, cfg, now).await? {
        return Ok(Outcome::Skip("daily_cap".into()));
    }
    let account = load_account(&db.read, &site.account_id).await?;
    let row: Option<(ConversionStatus, Option<String>, String)> = sqlx::query_as(
        "SELECT status, customer_id, product_name FROM conversions WHERE id = ? AND site_id = ?",
    )
    .bind(conversion_id)
    .bind(site_id)
    .fetch_optional(&db.read)
    .await?;
    let Some((status, customer_id, product_name)) = row else {
        return Ok(Outcome::Skip("conversion not found".into()));
    };
    if status == ConversionStatus::Refunded {
        return Ok(Outcome::Skip("conversion refunded".into()));
    }
    let tpl = load_template(&db.read, &site.id, TemplateKind::ReminderEmail).await?;
    if !tpl.enabled {
        return Ok(Outcome::Skip("template disabled".into()));
    }
    let Some(customer_id) = customer_id else {
        return Ok(Outcome::Skip("no customer".into()));
    };
    let customer: (String, String, Option<String>, Option<String>) =
        sqlx::query_as("SELECT id, name, email, phone FROM customers WHERE id = ? AND site_id = ?")
            .bind(&customer_id)
            .bind(&site.id)
            .fetch_one(&db.read)
            .await?;
    if customer.2.as_deref().is_some_and(mail::is_undeliverable) {
        return Ok(Outcome::Skip("undeliverable_domain".into()));
    }
    let buyer = {
        let mut conn = db.read.acquire().await?;
        affiliates::find_for_buyer(
            &mut conn,
            &site.id,
            Some(&customer.0),
            customer.2.as_deref(),
            customer.3.as_deref(),
        )
        .await?
    };
    let Some(buyer) = buyer else {
        return Ok(Outcome::Skip("buyer is not an affiliate".into()));
    };
    let prog = program::load(&db.read, &site.id).await?;
    let st = affiliates::stats(db, &site.id, &buyer.id).await?;
    let mut vars = affiliates::affiliate_vars(cfg, &site, &buyer, prog.as_ref());
    vars.insert("produk".into(), product_name);
    vars.insert("jumlah_ajak".into(), st.referrals_l1.to_string());
    let rendered = render_template(&tpl, &vars, false);
    let kit = affiliates::build_share_kit(db, cfg, &site, &account, &buyer, prog.as_ref()).await?;

    let mut tx = db.write.begin().await?;
    if let Some(email) = &customer.2 {
        jobs::enqueue(
            &mut tx,
            "send_email",
            Some(&site.id),
            serde_json::json!({
                "to": email,
                "kind": "reminder_email",
                "site_id": site.id,
                "vars": vars,
            }),
            time::now(),
        )
        .await?;
    }
    webhooks::emit(
        &mut tx,
        &site.id,
        "reminder.due",
        serde_json::json!({
            "conversion_id": conversion_id,
            "customer": { "id": customer.0, "name": customer.1, "email": customer.2, "phone": customer.3 },
            "subject": rendered.subject,
            "message": rendered.body,
            "share_kit": kit,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(Outcome::Done)
}

async fn deliver_webhook(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    http: &reqwest::Client,
    job: &Job,
    now: i64,
) -> Result<Outcome> {
    let p = &job.payload;
    let webhook_id = str_field(p, "webhook_id")?;
    let event = str_field(p, "event")?;
    let event_id = p
        .get("event_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("evt_job{}", job.id));
    let payload = p.get("payload").cloned().unwrap_or(serde_json::Value::Null);
    let sent = webhooks::deliver(
        db,
        cfg,
        secrets,
        http,
        job.site_id.as_deref(),
        webhook_id,
        event,
        &event_id,
        &payload,
        now,
    )
    .await?;
    Ok(if sent {
        Outcome::Done
    } else {
        Outcome::Skip("webhook missing or inactive".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tular_core::{
        mail::LogMailer,
        testing::{test_config, test_db},
    };

    #[tokio::test]
    async fn run_stops_on_shutdown() {
        let (db, _d) = test_db().await;
        let cfg = Arc::new(test_config());
        let secrets = Arc::new(cfg.secrets().unwrap());
        let token = CancellationToken::new();
        let handle = tokio::spawn(run(db, cfg, secrets, Arc::new(LogMailer), token.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!handle.is_finished());
        token.cancel();
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("worker stops promptly")
            .unwrap();
    }
}
