use crate::{
    Account, Config, Db, Locale, Secrets, Site, SiteCtx,
    error::{Error, Result, invalid},
    ids::new_id,
    limits::{self, LimitKind},
    time,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct NewSite {
    pub name: String,
    pub url: String,
    pub slug: Option<String>,
    pub currency: Option<String>,
    pub timezone: Option<String>,
    /// Defaults to the account language.
    pub locale: Option<Locale>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct SitePatch {
    pub name: Option<String>,
    pub url: Option<String>,
    pub allowed_origins: Option<Vec<String>>,
    pub branding: Option<bool>,
    pub timezone: Option<String>,
    pub locale: Option<Locale>,
}

const MAX_SLUG: usize = 32;

/// a-z0-9 and single dashes, at most 32 chars, no leading/trailing dash.
pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    out.truncate(MAX_SLUG);
    out.trim_matches('-').to_string()
}

fn validate_url(url: &str) -> Result<String> {
    let url = url.trim();
    let parsed = url::Url::parse(url)
        .map_err(|_| invalid("url", "invalid_url", "url must be a valid http(s) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(invalid(
            "url",
            "invalid_url",
            "url must be a valid http(s) URL",
        ));
    }
    Ok(url.to_string())
}

fn validate_timezone(tz: &str) -> Result<String> {
    let tz = tz.trim();
    jiff::tz::TimeZone::get(tz)
        .map_err(|_| invalid("timezone", "invalid_timezone", "unknown IANA timezone"))?;
    Ok(tz.to_string())
}

fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(invalid(
            "name",
            "invalid_name",
            "name must be 1 to 100 characters",
        ));
    }
    Ok(name.to_string())
}

/// Normalize an origin to `scheme://host[:port]` without path or trailing slash.
fn normalize_origin(o: &str) -> Result<String> {
    let bad = || {
        invalid(
            "allowed_origins",
            "invalid_origin",
            "origins must look like https://example.com",
        )
    };
    let u = url::Url::parse(o.trim()).map_err(|_| bad())?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return Err(bad());
    }
    Ok(u.origin().ascii_serialization())
}

fn exponent_for(currency: &str) -> i64 {
    match currency {
        "IDR" | "JPY" | "KRW" | "VND" => 0,
        _ => 2,
    }
}

pub async fn create(db: &Db, cfg: &Config, account: &Account, input: NewSite) -> Result<Site> {
    limits::check(db, cfg, account, LimitKind::Sites).await?;
    let name = validate_name(&input.name)?;
    let url = validate_url(&input.url)?;
    let tz = match input.timezone.as_deref() {
        Some(t) if !t.trim().is_empty() => validate_timezone(t)?,
        _ => "Asia/Jakarta".to_string(),
    };
    let currency = match input.currency.as_deref() {
        Some(c) if !c.trim().is_empty() => {
            let c = c.trim().to_uppercase();
            if c.len() != 3 || !c.chars().all(|x| x.is_ascii_alphabetic()) {
                return Err(invalid(
                    "currency",
                    "invalid_currency",
                    "currency must be a 3 letter code",
                ));
            }
            c
        }
        _ => "IDR".to_string(),
    };
    let explicit = input.slug.as_deref().map(slugify).filter(|s| !s.is_empty());
    if input.slug.as_deref().is_some_and(|s| !s.trim().is_empty()) && explicit.is_none() {
        return Err(invalid(
            "slug",
            "invalid_slug",
            "slug needs letters or digits",
        ));
    }

    // One writer connection: the check and the insert cannot interleave with another writer.
    let mut tx = db.write.begin().await?;
    let slug = match explicit {
        Some(s) => {
            if slug_taken(&mut tx, &s).await? {
                return Err(Error::Conflict("slug already taken".into()));
            }
            s
        }
        None => {
            let base = {
                let s = slugify(&name);
                if s.is_empty() { "site".to_string() } else { s }
            };
            let mut candidate = base.clone();
            let mut n = 2;
            while slug_taken(&mut tx, &candidate).await? {
                let suffix = format!("-{n}");
                let keep = MAX_SLUG.saturating_sub(suffix.len());
                let stem: String = base.chars().take(keep).collect();
                candidate = format!("{}{suffix}", stem.trim_end_matches('-'));
                n += 1;
            }
            candidate
        }
    };
    let site = sqlx::query_as::<_, Site>(
        "INSERT INTO sites (id, account_id, slug, name, url, currency, currency_exponent, timezone, created_at, locale)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
    )
    .bind(new_id("site"))
    .bind(&account.id)
    .bind(&slug)
    .bind(&name)
    .bind(&url)
    .bind(&currency)
    .bind(exponent_for(&currency))
    .bind(&tz)
    .bind(time::now())
    .bind(input.locale.unwrap_or(account.locale))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(site)
}

async fn slug_taken(conn: &mut sqlx::SqliteConnection, slug: &str) -> Result<bool> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sites WHERE slug = ?")
        .bind(slug)
        .fetch_one(conn)
        .await?;
    Ok(n > 0)
}

pub async fn list(db: &Db, account_id: &str) -> Result<Vec<Site>> {
    Ok(sqlx::query_as::<_, Site>(
        "SELECT * FROM sites WHERE account_id = ? AND archived_at IS NULL ORDER BY created_at, id",
    )
    .bind(account_id)
    .fetch_all(&db.read)
    .await?)
}

/// Resolve a slug or id to one of the account's sites; any other site is NotFound.
pub async fn resolve(db: &Db, account: &Account, site_ref: &str) -> Result<Site> {
    Ok(sqlx::query_as::<_, Site>(
        "SELECT * FROM sites WHERE (slug = ? OR id = ?) AND account_id = ? AND archived_at IS NULL",
    )
    .bind(site_ref.trim())
    .bind(site_ref.trim())
    .bind(&account.id)
    .fetch_one(&db.read)
    .await?)
}

/// Public lookup (`/r/{slug}`, `/j/{slug}`).
pub async fn by_slug(db: &Db, slug: &str) -> Result<Site> {
    Ok(
        sqlx::query_as::<_, Site>("SELECT * FROM sites WHERE slug = ? AND archived_at IS NULL")
            .bind(slug.trim().to_lowercase())
            .fetch_one(&db.read)
            .await?,
    )
}

pub async fn update(db: &Db, cfg: &Config, ctx: &SiteCtx, patch: SitePatch) -> Result<Site> {
    let name = patch.name.as_deref().map(validate_name).transpose()?;
    let url = patch.url.as_deref().map(validate_url).transpose()?;
    let tz = patch
        .timezone
        .as_deref()
        .map(validate_timezone)
        .transpose()?;
    let origins = patch
        .allowed_origins
        .as_ref()
        .map(|v| {
            let mut out: Vec<String> = Vec::new();
            for o in v {
                let n = normalize_origin(o)?;
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            if out.len() > 50 {
                return Err(invalid(
                    "allowed_origins",
                    "too_many_origins",
                    "at most 50 origins",
                ));
            }
            Ok(serde_json::to_string(&out)?)
        })
        .transpose()?;
    if patch.branding == Some(false) {
        limits::check(db, cfg, &ctx.account, LimitKind::RemoveBranding).await?;
    }
    Ok(sqlx::query_as::<_, Site>(
        "UPDATE sites SET
           name = COALESCE(?, name),
           url = COALESCE(?, url),
           timezone = COALESCE(?, timezone),
           allowed_origins = COALESCE(?, allowed_origins),
           branding = COALESCE(?, branding),
           locale = COALESCE(?, locale)
         WHERE id = ? AND account_id = ? RETURNING *",
    )
    .bind(name)
    .bind(url)
    .bind(tz)
    .bind(origins)
    .bind(patch.branding)
    .bind(patch.locale)
    .bind(&ctx.site.id)
    .bind(&ctx.account.id)
    .fetch_one(&db.write)
    .await?)
}

/// Masked stand-in for the SMTP password when a stored URL is shown again.
pub const SMTP_MASK: &str = "********";

/// What the settings page may show about a site's own SMTP: never the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpView {
    /// `smtps://user:********@host:465`
    pub masked_url: String,
    pub from: Option<String>,
}

fn mask_url(u: &url::Url) -> String {
    let mut m = u.clone();
    if m.password().is_some() {
        let _ = m.set_password(Some(SMTP_MASK));
    }
    m.to_string()
}

/// The decrypted own-SMTP URL of the site (worker and test-mail use only).
pub fn smtp_url(secrets: &Secrets, site: &Site) -> Result<Option<String>> {
    match site.smtp_url_enc.as_deref() {
        Some(enc) if !enc.is_empty() => Ok(Some(secrets.decrypt(enc)?)),
        _ => Ok(None),
    }
}

/// Masked view of the stored SMTP settings, or `None` when the site uses Tular's mail server.
pub fn smtp_view(secrets: &Secrets, site: &Site) -> Option<SmtpView> {
    let raw = smtp_url(secrets, site).ok().flatten()?;
    let u = url::Url::parse(&raw).ok()?;
    Some(SmtpView {
        masked_url: mask_url(&u),
        from: site.mail_from.clone(),
    })
}

/// Store the site's own SMTP. `url` is `smtp(s)://user:pass@host:port`. If `url` carries the
/// mask password ([`SMTP_MASK`], as shown by [`smtp_view`]) the stored password is kept.
/// Hosted mode rejects hosts that are not public addresses.
pub async fn set_smtp(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    url: &str,
    from: Option<&str>,
) -> Result<Site> {
    let mut parsed = crate::mail::parse_smtp_url(url)?;
    if parsed.password() == Some(SMTP_MASK) {
        let old = smtp_url(secrets, &ctx.site)?
            .and_then(|s| url::Url::parse(&s).ok())
            .ok_or_else(|| {
                invalid(
                    "smtp_url",
                    "invalid_smtp_url",
                    "type the SMTP password, there is no stored one",
                )
            })?;
        let _ = parsed.set_password(old.password());
    }
    // An explicit From is stored as typed; an implicit one (the SMTP user) is validated but not stored.
    let from = from.map(str::trim).filter(|s| !s.is_empty());
    crate::mail::resolve_from(&parsed, from)?;
    let host = parsed.host_str().unwrap_or_default().to_string();
    let port = parsed.port().unwrap_or(0);
    crate::netguard::check_host(cfg, &host, port).await?;
    let enc = secrets.encrypt(parsed.as_str());
    Ok(sqlx::query_as::<_, Site>(
        "UPDATE sites SET smtp_url_enc = ?, mail_from = ? WHERE id = ? AND account_id = ? RETURNING *",
    )
    .bind(enc)
    .bind(from)
    .bind(&ctx.site.id)
    .bind(&ctx.account.id)
    .fetch_one(&db.write)
    .await?)
}

/// Back to Tular's mail server.
pub async fn clear_smtp(db: &Db, ctx: &SiteCtx) -> Result<Site> {
    Ok(sqlx::query_as::<_, Site>(
        "UPDATE sites SET smtp_url_enc = NULL, mail_from = NULL WHERE id = ? AND account_id = ? RETURNING *",
    )
    .bind(&ctx.site.id)
    .bind(&ctx.account.id)
    .fetch_one(&db.write)
    .await?)
}
