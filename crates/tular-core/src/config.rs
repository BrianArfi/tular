use anyhow::{Context, anyhow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Hosted,
    Selfhost,
}

#[derive(Clone)]
pub struct Config {
    pub bind: String,
    pub base_url: String,
    pub database: String,
    /// Master secret (base64, 32 bytes). `None` when unset; `secrets()` then fails with a hint.
    pub secret_key: Option<String>,
    pub mode: Mode,
    pub branding: bool,
    pub smtp_url: Option<String>,
    pub mail_from: String,
    /// Lowercased.
    pub admin_emails: Vec<String>,
    pub upgrade_wa: String,
    /// `TULAR_UPGRADE_EMAIL`: mailto target of the upgrade CTA on English pages (falls back to WhatsApp).
    pub upgrade_email: String,
    pub contact: String,
    pub trust_proxy: bool,
    pub hold_minutes: i64,
    /// `TULAR_EMAIL_DAILY_CAP`: max emails the worker sends per UTC day across all sites.
    /// `None` = no cap. Login emails are not counted.
    pub email_daily_cap: Option<i64>,
    /// `TULAR_DEMO_SITE`: slug of the site behind the live `/demo` shop. Unset = demo is the
    /// static paste-a-key page and `POST /demo/checkout` is 404.
    pub demo_site: Option<String>,
    /// `TULAR_DEMO_PK`: that site's publishable key, prefilled into `/demo`.
    pub demo_pk: Option<String>,
    /// `TULAR_DEMO_PROMO`: promo id for the slot counter on `/demo`.
    pub demo_promo: Option<String>,
}

fn truthy(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// Build from any key lookup (used by tests so they do not touch process env).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let non_empty = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mode = match non_empty("TULAR_MODE").as_deref() {
            None | Some("selfhost") => Mode::Selfhost,
            Some("hosted") => Mode::Hosted,
            Some(other) => {
                return Err(anyhow!(
                    "TULAR_MODE must be hosted or selfhost, got {other}"
                ));
            }
        };
        let hold_minutes = match non_empty("TULAR_HOLD_MINUTES") {
            Some(v) => v
                .parse::<i64>()
                .context("TULAR_HOLD_MINUTES must be an integer")?,
            None => 15,
        };
        if hold_minutes < 1 {
            return Err(anyhow!("TULAR_HOLD_MINUTES must be at least 1"));
        }
        let email_daily_cap = match non_empty("TULAR_EMAIL_DAILY_CAP") {
            Some(v) => {
                let n = v
                    .parse::<i64>()
                    .context("TULAR_EMAIL_DAILY_CAP must be an integer")?;
                if n < 0 {
                    return Err(anyhow!("TULAR_EMAIL_DAILY_CAP must be 0 or more"));
                }
                Some(n)
            }
            None => None,
        };
        Ok(Self {
            bind: non_empty("TULAR_BIND").unwrap_or_else(|| "127.0.0.1:8080".into()),
            base_url: non_empty("TULAR_BASE_URL")
                .unwrap_or_else(|| "http://localhost:8080".into())
                .trim_end_matches('/')
                .to_string(),
            database: non_empty("TULAR_DATABASE").unwrap_or_else(|| "./data/tular.db".into()),
            secret_key: non_empty("TULAR_SECRET_KEY"),
            mode,
            branding: non_empty("TULAR_BRANDING")
                .map(|v| truthy(&v))
                .unwrap_or(true),
            smtp_url: non_empty("TULAR_SMTP_URL"),
            mail_from: non_empty("TULAR_MAIL_FROM")
                .unwrap_or_else(|| "Tular <noreply@localhost>".into()),
            admin_emails: non_empty("TULAR_ADMIN_EMAILS")
                .map(|v| {
                    v.split(',')
                        .map(|e| e.trim().to_lowercase())
                        .filter(|e| !e.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            upgrade_wa: non_empty("TULAR_UPGRADE_WA").unwrap_or_default(),
            upgrade_email: non_empty("TULAR_UPGRADE_EMAIL").unwrap_or_default(),
            contact: non_empty("TULAR_CONTACT").unwrap_or_default(),
            trust_proxy: non_empty("TULAR_TRUST_PROXY")
                .map(|v| truthy(&v))
                .unwrap_or(false),
            hold_minutes,
            email_daily_cap,
            demo_site: non_empty("TULAR_DEMO_SITE"),
            demo_pk: non_empty("TULAR_DEMO_PK"),
            demo_promo: non_empty("TULAR_DEMO_PROMO"),
        })
    }

    pub fn is_hosted(&self) -> bool {
        self.mode == Mode::Hosted
    }

    pub fn is_https(&self) -> bool {
        self.base_url.starts_with("https://")
    }

    /// Derive subkeys; errors with a hint when `TULAR_SECRET_KEY` is missing or invalid.
    pub fn secrets(&self) -> anyhow::Result<crate::crypto::Secrets> {
        let key = self.secret_key.as_deref().ok_or_else(|| {
            anyhow!(
                "TULAR_SECRET_KEY is not set. Generate one with `tular gen-secret` and export it as TULAR_SECRET_KEY."
            )
        })?;
        crate::crypto::Secrets::from_master_b64(key)
            .map_err(|e| anyhow!("TULAR_SECRET_KEY is invalid: {e}"))
    }
}

/// Debug output must never leak the master secret or the SMTP credentials.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("bind", &self.bind)
            .field("base_url", &self.base_url)
            .field("database", &self.database)
            .field(
                "secret_key",
                &self.secret_key.as_ref().map(|_| "<redacted>"),
            )
            .field("mode", &self.mode)
            .field("branding", &self.branding)
            .field("smtp_url", &self.smtp_url.as_ref().map(|_| "<redacted>"))
            .field("mail_from", &self.mail_from)
            .field("admin_emails", &self.admin_emails)
            .field("upgrade_wa", &self.upgrade_wa)
            .field("upgrade_email", &self.upgrade_email)
            .field("contact", &self.contact)
            .field("trust_proxy", &self.trust_proxy)
            .field("hold_minutes", &self.hold_minutes)
            .field("email_daily_cap", &self.email_daily_cap)
            .field("demo_site", &self.demo_site)
            .field("demo_promo", &self.demo_promo)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> anyhow::Result<Config> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| m.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = cfg(&[]).unwrap();
        assert_eq!(c.bind, "127.0.0.1:8080");
        assert!(!c.is_hosted());
        assert!(c.branding);
        assert_eq!(c.hold_minutes, 15);
        assert!(c.secrets().is_err());
        assert_eq!(c.email_daily_cap, None);
        assert!(c.demo_site.is_none() && c.demo_pk.is_none() && c.demo_promo.is_none());
    }

    #[test]
    fn demo_env() {
        let c = cfg(&[
            ("TULAR_DEMO_SITE", "demo"),
            ("TULAR_DEMO_PK", "tular_pk_x"),
            ("TULAR_DEMO_PROMO", " prm_1 "),
        ])
        .unwrap();
        assert_eq!(c.demo_site.as_deref(), Some("demo"));
        assert_eq!(c.demo_pk.as_deref(), Some("tular_pk_x"));
        assert_eq!(c.demo_promo.as_deref(), Some("prm_1"));
    }

    #[test]
    fn email_daily_cap_parses() {
        assert_eq!(
            cfg(&[("TULAR_EMAIL_DAILY_CAP", " 200 ")])
                .unwrap()
                .email_daily_cap,
            Some(200)
        );
        assert_eq!(
            cfg(&[("TULAR_EMAIL_DAILY_CAP", "")])
                .unwrap()
                .email_daily_cap,
            None
        );
        assert!(cfg(&[("TULAR_EMAIL_DAILY_CAP", "lots")]).is_err());
        assert!(cfg(&[("TULAR_EMAIL_DAILY_CAP", "-1")]).is_err());
    }

    #[test]
    fn parses_values() {
        let c = cfg(&[
            ("TULAR_MODE", "hosted"),
            ("TULAR_ADMIN_EMAILS", "A@x.com, b@y.com ,"),
            ("TULAR_BASE_URL", "https://tular.example.com/"),
            ("TULAR_BRANDING", "false"),
        ])
        .unwrap();
        assert!(c.is_hosted());
        assert!(c.is_https());
        assert!(!c.branding);
        assert_eq!(c.admin_emails, vec!["a@x.com", "b@y.com"]);
        assert_eq!(c.base_url, "https://tular.example.com");
        assert!(cfg(&[("TULAR_MODE", "weird")]).is_err());
    }
}
