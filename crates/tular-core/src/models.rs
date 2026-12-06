use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use utoipa::ToSchema;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    ToSchema,
    JsonSchema,
    sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum Plan {
    Free,
    Pro,
    Business,
    Selfhost,
}

impl Plan {
    pub fn as_str(&self) -> &'static str {
        match self {
            Plan::Free => "free",
            Plan::Pro => "pro",
            Plan::Business => "business",
            Plan::Selfhost => "selfhost",
        }
    }
}

impl std::str::FromStr for Plan {
    type Err = crate::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "free" => Ok(Plan::Free),
            "pro" => Ok(Plan::Pro),
            "business" => Ok(Plan::Business),
            "selfhost" => Ok(Plan::Selfhost),
            _ => Err(crate::invalid(
                "plan",
                "invalid_plan",
                "plan must be free, pro, business or selfhost",
            )),
        }
    }
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    ToSchema,
    JsonSchema,
    sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum KeyKind {
    Pk,
    Sk,
    Ak,
}

impl KeyKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            KeyKind::Pk => "pk",
            KeyKind::Sk => "sk",
            KeyKind::Ak => "ak",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub name: String,
    pub wa: String,
    pub plan: Plan,
    pub is_admin: bool,
    pub marketing_consent: bool,
    pub onboarded: bool,
    /// Panel and account email language.
    pub locale: crate::Locale,
    pub created_at: i64,
    pub last_login_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct Site {
    pub id: String,
    pub account_id: String,
    pub slug: String,
    pub name: String,
    pub url: String,
    pub currency: String,
    pub currency_exponent: i64,
    pub timezone: String,
    #[sqlx(json)]
    pub allowed_origins: Vec<String>,
    pub branding: bool,
    /// Language of the portal, emails, widget and share message.
    pub locale: crate::Locale,
    /// From header for the site's own SMTP (`None` = the SMTP user).
    pub mail_from: Option<String>,
    /// Encrypted own-SMTP URL. Never serialized: the API shows `has_smtp` only.
    #[serde(
        rename = "has_smtp",
        serialize_with = "ser_present",
        deserialize_with = "de_present",
        default
    )]
    #[schemars(with = "bool")]
    #[schema(value_type = bool)]
    pub smtp_url_enc: Option<String>,
    pub created_at: i64,
    pub archived_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct ApiKeyInfo {
    pub id: String,
    pub account_id: String,
    pub site_id: Option<String>,
    pub kind: KeyKind,
    pub name: String,
    pub prefix: String,
    pub last_used_at: Option<i64>,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct Product {
    pub id: String,
    pub site_id: String,
    pub sku: String,
    pub name: String,
    pub price: i64,
    pub active: bool,
    pub created_at: i64,
}

/// Admin listing row.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema, FromRow)]
pub struct AccountSummary {
    pub id: String,
    pub email: String,
    pub name: String,
    pub wa: String,
    pub plan: Plan,
    pub is_admin: bool,
    pub marketing_consent: bool,
    pub onboarded: bool,
    pub created_at: i64,
    pub last_login_at: Option<i64>,
    pub sites: i64,
    pub conversions_30d: i64,
}

fn ser_present<S: serde::Serializer>(v: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_bool(v.is_some())
}

fn de_present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(bool::deserialize(d)?.then(String::new))
}

impl Site {
    /// Whether the site sends its emails through its own SMTP server.
    pub fn has_smtp(&self) -> bool {
        self.smtp_url_enc.is_some()
    }
}
