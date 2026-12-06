use crate::{Config, error::Result};
use anyhow::Context;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, header::ContentType},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
}

/// Addresses that can never receive mail (reserved TLDs, RFC 2606 example domains).
/// The worker skips them with reason `undeliverable_domain` instead of bouncing.
pub fn is_undeliverable(addr: &str) -> bool {
    let domain = addr
        .rsplit_once('@')
        .map(|(_, d)| d)
        .unwrap_or("")
        .trim()
        .trim_end_matches('>')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if domain.is_empty() {
        return true;
    }
    const TLDS: [&str; 4] = [".invalid", ".test", ".example", ".localhost"];
    const EXACT: [&str; 3] = ["example.com", "example.org", "example.net"];
    domain == "localhost"
        || TLDS.iter().any(|t| domain.ends_with(t) || domain == t[1..])
        || EXACT.contains(&domain.as_str())
}

pub trait Mailer: Send + Sync {
    fn send(&self, e: Email) -> BoxFuture<'_, Result<()>>;
}

/// Sends through SMTP (rustls). Plain text only.
pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    pub fn new(smtp_url: &str, from: &str) -> anyhow::Result<Self> {
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(smtp_url)
            .context("invalid TULAR_SMTP_URL")?
            .timeout(Some(Duration::from_secs(20)))
            .build();
        let from: Mailbox = from.parse().context("invalid TULAR_MAIL_FROM")?;
        Ok(Self { transport, from })
    }
}

impl Mailer for SmtpMailer {
    fn send(&self, e: Email) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let to: Mailbox = e
                .to
                .parse()
                .map_err(|_| crate::invalid("to", "invalid_email", "invalid recipient address"))?;
            let msg = Message::builder()
                .from(self.from.clone())
                .to(to)
                .subject(e.subject)
                .header(ContentType::TEXT_PLAIN)
                .body(e.text)
                .context("cannot build email")?;
            self.transport.send(msg).await.context("smtp send failed")?;
            Ok(())
        })
    }
}

/// Validates an own-SMTP URL: `smtp://` or `smtps://`, a host and an explicit port.
pub fn parse_smtp_url(raw: &str) -> Result<url::Url> {
    let bad = |msg: &str| crate::invalid("smtp_url", "invalid_smtp_url", msg);
    let u = url::Url::parse(raw.trim())
        .map_err(|_| bad("SMTP URL must look like smtps://user:password@host:465"))?;
    if !matches!(u.scheme(), "smtp" | "smtps") {
        return Err(bad("SMTP URL must start with smtp:// or smtps://"));
    }
    if u.host_str().is_none_or(str::is_empty) {
        return Err(bad("SMTP URL has no host"));
    }
    if u.port().is_none() {
        return Err(bad("SMTP URL needs a port, for example :465 or :587"));
    }
    Ok(u)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(h) = s.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(h, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// User name of the SMTP URL, percent-decoded.
pub fn smtp_user(u: &url::Url) -> String {
    percent_decode(u.username())
}

/// Password of the SMTP URL, percent-decoded.
pub fn smtp_password(u: &url::Url) -> String {
    percent_decode(u.password().unwrap_or(""))
}

/// The From header: `mail_from` when set, otherwise the SMTP user (which must then be an address).
pub fn resolve_from(u: &url::Url, mail_from: Option<&str>) -> Result<String> {
    let from = match mail_from.map(str::trim).filter(|s| !s.is_empty()) {
        Some(f) => f.to_string(),
        None => smtp_user(u),
    };
    from.parse::<Mailbox>().map_err(|_| {
        crate::invalid(
            "mail_from",
            "invalid_mail_from",
            "set a From address, for example Shop <hello@example.com>",
        )
    })?;
    Ok(from)
}

/// Removes the password (and the URL it came from) from an error message before showing it.
pub fn redact_smtp(msg: &str, u: &url::Url) -> String {
    let mut out = msg.to_string();
    let pw = smtp_password(u);
    for secret in [pw.as_str(), u.password().unwrap_or("")] {
        if secret.len() >= 3 {
            out = out.replace(secret, "***");
        }
    }
    out
}

/// Builds the mailer for one site from its decrypted SMTP URL and From header.
pub type MailerFactory =
    Box<dyn Fn(&str, &str) -> anyhow::Result<Arc<dyn Mailer>> + Send + Sync + 'static>;
type MailerCache = Mutex<HashMap<String, (String, Arc<dyn Mailer>)>>;

/// Per-site mailers (own SMTP), cached by site and invalidated when the stored settings change.
pub struct SiteMailers {
    factory: MailerFactory,
    cache: MailerCache,
}

impl SiteMailers {
    /// Real SMTP transports.
    pub fn smtp() -> Self {
        Self::with_factory(Box::new(|url, from| {
            Ok(Arc::new(SmtpMailer::new(url, from)?) as Arc<dyn Mailer>)
        }))
    }

    /// Custom factory: the seam tests use to capture mail per site.
    pub fn with_factory(factory: MailerFactory) -> Self {
        Self {
            factory,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Process-wide default (real SMTP), used when the caller does not pass its own.
    pub fn global() -> &'static SiteMailers {
        static G: OnceLock<SiteMailers> = OnceLock::new();
        G.get_or_init(SiteMailers::smtp)
    }

    /// `fingerprint` changes whenever the stored URL or From changes (the encrypted blob does,
    /// since every encryption uses a fresh nonce), which drops the cached transport.
    pub fn get(
        &self,
        site_id: &str,
        fingerprint: &str,
        url: &str,
        from: &str,
    ) -> anyhow::Result<Arc<dyn Mailer>> {
        let mut c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((fp, m)) = c.get(site_id)
            && fp == fingerprint
        {
            return Ok(m.clone());
        }
        let m = (self.factory)(url, from)?;
        c.insert(site_id.to_string(), (fingerprint.to_string(), m.clone()));
        Ok(m)
    }

    pub fn invalidate(&self, site_id: &str) {
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(site_id);
    }
}

/// Prints mails to the log (development, or SMTP not configured).
#[derive(Default)]
pub struct LogMailer;

impl Mailer for LogMailer {
    fn send(&self, e: Email) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            tracing::info!(to = %e.to, subject = %e.subject, "mail (not sent, LogMailer)\n{}", e.text);
            Ok(())
        })
    }
}

/// Collects mails in memory (tests).
#[derive(Default)]
pub struct MemoryMailer {
    pub sent: Mutex<Vec<Email>>,
}

impl MemoryMailer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take(&self) -> Vec<Email> {
        std::mem::take(&mut *self.sent.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

impl Mailer for MemoryMailer {
    fn send(&self, e: Email) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.sent.lock().unwrap_or_else(|p| p.into_inner()).push(e);
            Ok(())
        })
    }
}

pub fn from_config(cfg: &Config) -> Arc<dyn Mailer> {
    match &cfg.smtp_url {
        Some(url) => match SmtpMailer::new(url, &cfg.mail_from) {
            Ok(m) => Arc::new(m),
            Err(e) => {
                tracing::error!("SMTP mailer disabled, falling back to log: {e:#}");
                Arc::new(LogMailer)
            }
        },
        None => Arc::new(LogMailer),
    }
}

#[cfg(test)]
mod undeliverable_tests {
    use super::is_undeliverable;

    #[test]
    fn reserved_domains() {
        for a in [
            "a@demo.invalid",
            "a@x.test",
            "a@foo.example",
            "a@bar.localhost",
            "a@example.com",
            "A@EXAMPLE.ORG",
            "a@example.net",
            "a@invalid",
        ] {
            assert!(is_undeliverable(a), "{a}");
        }
        for a in [
            "a@gmail.com",
            "a@sub.example.com",
            "a@myexample.com",
            "a@test.dev",
        ] {
            assert!(!is_undeliverable(a), "{a}");
        }
    }
}
