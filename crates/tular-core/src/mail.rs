use crate::{Config, error::Result};
use anyhow::Context;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, header::ContentType},
};
use serde::{Deserialize, Serialize};
use std::{future::Future, pin::Pin, sync::Arc, sync::Mutex};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Email {
    pub to: String,
    pub subject: String,
    pub text: String,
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
