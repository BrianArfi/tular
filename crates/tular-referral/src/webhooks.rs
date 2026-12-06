use crate::{types::*, util::audit_tx};
use sqlx::SqliteConnection;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use tular_core::{
    Config, Db, Error, Result, Secrets, SiteCtx,
    crypto::{constant_time_eq, hmac_sha256_hex, random_token},
    ids::new_id,
    invalid, jobs, time,
};
use url::Url;

pub const KNOWN_EVENTS: [&str; 6] = [
    "conversion.created",
    "conversion.refunded",
    "affiliate.created",
    "commission.approved",
    "payout.paid",
    "reminder.due",
];

const MAX_WEBHOOKS_PER_SITE: i64 = 20;

#[derive(Debug, sqlx::FromRow)]
struct WhRow {
    id: String,
    url: String,
    events: String,
    active: bool,
    created_at: i64,
}

impl WhRow {
    fn dto(self) -> Webhook {
        Webhook {
            id: self.id,
            url: self.url,
            events: serde_json::from_str(&self.events).unwrap_or_else(|_| vec!["*".into()]),
            active: self.active,
            created_at: time::to_rfc3339(self.created_at),
        }
    }
}

pub async fn list(db: &Db, ctx: &SiteCtx) -> Result<Vec<Webhook>> {
    let rows = sqlx::query_as::<_, WhRow>(
        "SELECT id, url, events, active, created_at FROM webhooks WHERE site_id = ? ORDER BY created_at, id",
    )
    .bind(&ctx.site.id)
    .fetch_all(&db.read)
    .await?;
    Ok(rows.into_iter().map(WhRow::dto).collect())
}

/// Public means: reachable from the internet, not loopback, private, link-local,
/// CGNAT, unique-local, multicast, unspecified or otherwise reserved.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // 192.0.0.0/24
        || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
        || (o[0] == 198 && (o[1] & 0b1111_1110) == 18) // 198.18.0.0/15
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
        || (s[0] & 0xffc0) == 0xfe80 // link local fe80::/10
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
        || (s[0] == 0x0064 && s[1] == 0xff9b) // NAT64
        || s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0) // discard
}

fn blocked(msg: &str) -> Error {
    invalid("url", "blocked_destination", msg)
}

/// Validate a destination and return the addresses it resolves to. In hosted mode the URL
/// must be https and every resolved address public; selfhost accepts http(s) anywhere.
pub async fn check_url(cfg: &Config, raw: &str) -> Result<(Url, Vec<SocketAddr>)> {
    let url = Url::parse(raw.trim()).map_err(|_| invalid("url", "invalid_url", "invalid URL"))?;
    let hosted = cfg.is_hosted();
    match url.scheme() {
        "https" => {}
        "http" if !hosted => {}
        _ => {
            return Err(invalid(
                "url",
                "invalid_url",
                if hosted {
                    "webhook URL must use https"
                } else {
                    "webhook URL must use http or https"
                },
            ));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "url",
            "invalid_url",
            "credentials in URL are not allowed",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| invalid("url", "invalid_url", "URL has no host"))?
        .to_string();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| invalid("url", "invalid_url", "URL has no port"))?;
    let addrs: Vec<SocketAddr> = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| invalid("url", "unresolvable_host", "host does not resolve"))?
            .collect(),
    };
    if addrs.is_empty() {
        return Err(invalid("url", "unresolvable_host", "host does not resolve"));
    }
    if hosted {
        if let Ok(own) = Url::parse(&cfg.base_url)
            && own
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(&host))
        {
            return Err(blocked("destination is not allowed"));
        }
        if addrs.iter().any(|a| !is_public_ip(a.ip())) {
            return Err(blocked("destination is not a public address"));
        }
    }
    Ok((url, addrs))
}

pub async fn create(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    url: &str,
    events: Vec<String>,
) -> Result<CreatedWebhook> {
    let (parsed, _) = check_url(cfg, url).await?;
    let mut events: Vec<String> = events
        .into_iter()
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .collect();
    if events.is_empty() {
        events.push("*".into());
    }
    for e in &events {
        if e != "*" && !KNOWN_EVENTS.contains(&e.as_str()) {
            return Err(invalid("events", "unknown_event", "unknown event name"));
        }
    }
    events.sort();
    events.dedup();
    let secret = format!("whsec_{}", random_token(24));
    let id = new_id("whk");
    let now = time::now();
    let mut tx = db.write.begin().await?;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM webhooks WHERE site_id = ?")
        .bind(&ctx.site.id)
        .fetch_one(&mut *tx)
        .await?;
    if n >= MAX_WEBHOOKS_PER_SITE {
        return Err(Error::LimitExceeded {
            what: "webhooks".into(),
            limit: MAX_WEBHOOKS_PER_SITE,
        });
    }
    sqlx::query(
        "INSERT INTO webhooks (id, site_id, url, secret_enc, events, active, created_at) VALUES (?, ?, ?, ?, ?, 1, ?)",
    )
    .bind(&id)
    .bind(&ctx.site.id)
    .bind(parsed.as_str())
    .bind(secrets.encrypt(&secret))
    .bind(serde_json::to_string(&events)?)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "webhook.create",
        Some(&id),
        serde_json::json!({ "url": parsed.as_str() }),
    )
    .await?;
    tx.commit().await?;
    Ok(CreatedWebhook {
        webhook: Webhook {
            id,
            url: parsed.to_string(),
            events,
            active: true,
            created_at: time::to_rfc3339(now),
        },
        secret,
    })
}

pub async fn delete(db: &Db, ctx: &SiteCtx, id: &str) -> Result<()> {
    let r = sqlx::query("DELETE FROM webhooks WHERE id = ? AND site_id = ?")
        .bind(id)
        .bind(&ctx.site.id)
        .execute(&db.write)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}

pub async fn secret(db: &Db, secrets: &Secrets, ctx: &SiteCtx, id: &str) -> Result<String> {
    let enc: String =
        sqlx::query_scalar("SELECT secret_enc FROM webhooks WHERE id = ? AND site_id = ?")
            .bind(id)
            .bind(&ctx.site.id)
            .fetch_one(&db.read)
            .await?;
    secrets.decrypt(&enc)
}

/// Enqueue one `deliver_webhook` job per matching active webhook (inside the caller's transaction).
pub async fn emit(
    conn: &mut SqliteConnection,
    site_id: &str,
    event: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, events FROM webhooks WHERE site_id = ? AND active = 1")
            .bind(site_id)
            .fetch_all(&mut *conn)
            .await?;
    let now = time::now();
    for (id, events) in rows {
        let evs: Vec<String> = serde_json::from_str(&events).unwrap_or_default();
        if evs.iter().any(|e| e == "*" || e == event) {
            jobs::enqueue(
                &mut *conn,
                "deliver_webhook",
                Some(site_id),
                serde_json::json!({
                    "webhook_id": id,
                    "event": event,
                    "event_id": new_id("evt"),
                    "payload": payload,
                }),
                now,
            )
            .await?;
        }
    }
    Ok(())
}

/// `t=<unix>,v1=<hex hmac_sha256(secret, "<t>.<body>")>`
pub fn sign(secret: &str, ts: i64, body: &str) -> String {
    let sig = hmac_sha256_hex(secret.as_bytes(), format!("{ts}.{body}").as_bytes());
    format!("t={ts},v1={sig}")
}

/// Verify a `Tular-Signature` header (receiver side helper). `tolerance` in seconds.
pub fn verify_signature(secret: &str, header: &str, body: &str, now: i64, tolerance: i64) -> bool {
    let mut t = None;
    let mut v1 = None;
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => t = v.parse::<i64>().ok(),
            Some(("v1", v)) => v1 = Some(v.to_string()),
            _ => {}
        }
    }
    let (Some(t), Some(v1)) = (t, v1) else {
        return false;
    };
    if (now - t).abs() > tolerance {
        return false;
    }
    let expected = hmac_sha256_hex(secret.as_bytes(), format!("{t}.{body}").as_bytes());
    constant_time_eq(&expected, &v1)
}

/// Deliver one event. Err = retry later (non-2xx, network error, blocked destination).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn deliver(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    http: &reqwest::Client,
    site_id: Option<&str>,
    webhook_id: &str,
    event: &str,
    event_id: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<bool> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT url, secret_enc, active FROM webhooks WHERE id = ? AND (? IS NULL OR site_id = ?)",
    )
    .bind(webhook_id)
    .bind(site_id)
    .bind(site_id)
    .fetch_optional(&db.read)
    .await?;
    let Some((url, secret_enc, active)) = row else {
        return Ok(false);
    };
    if !active {
        return Ok(false);
    }
    let secret = secrets.decrypt(&secret_enc)?;
    let (parsed, addrs) = check_url(cfg, &url).await?;
    let body = serde_json::json!({
        "id": event_id,
        "type": event,
        "created_at": time::to_rfc3339(now),
        "data": payload,
    })
    .to_string();
    let client = if cfg.is_hosted() {
        // Pin the vetted addresses so a DNS change between check and connect cannot
        // redirect the request, and never follow redirects.
        let mut b = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        if let Some(host) = parsed.host_str()
            && host.parse::<IpAddr>().is_err()
        {
            b = b.resolve_to_addrs(host, &addrs);
        }
        b.build()
            .map_err(|e| Error::Internal(anyhow::anyhow!("http client: {e}")))?
    } else {
        http.clone()
    };
    let resp = client
        .post(parsed.as_str())
        .timeout(Duration::from_secs(10))
        .header("Content-Type", "application/json")
        .header("Tular-Event", event)
        .header("Tular-Signature", sign(&secret, now, &body))
        .header("User-Agent", "Tular-Webhooks/1")
        .body(body)
        .send()
        .await
        .map_err(|e| Error::Internal(anyhow::anyhow!("webhook request failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(Error::Internal(anyhow::anyhow!(
            "webhook endpoint answered HTTP {}",
            resp.status().as_u16()
        )));
    }
    Ok(true)
}
