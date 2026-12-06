use crate::{
    Account, ApiKeyInfo, Db, KeyKind, Principal, accounts,
    crypto::{random_base62, random_token, sha256_hex},
    error::{Error, Result, invalid},
    ids::new_id,
    time,
};

const LOGIN_TOKEN_TTL: i64 = 15 * 60;
const SESSION_TTL: i64 = 30 * 86_400;
const LAST_USED_GRANULARITY: i64 = 60;

/// New magic-link token (valid 15 minutes). Returns the raw token; only its hash is stored.
pub async fn create_login_token(db: &Db, email: &str) -> Result<String> {
    let email = accounts::normalize_email(email)?;
    let raw = random_token(32);
    let now = time::now();
    sqlx::query("DELETE FROM login_tokens WHERE expires_at < ?")
        .bind(now - 86_400)
        .execute(&db.write)
        .await?;
    sqlx::query(
        "INSERT INTO login_tokens (token_hash, email, expires_at, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind(sha256_hex(&raw))
    .bind(email)
    .bind(now + LOGIN_TOKEN_TTL)
    .bind(now)
    .execute(&db.write)
    .await?;
    Ok(raw)
}

/// Max login emails per address inside [`LOGIN_THROTTLE_WINDOW`].
pub const LOGIN_THROTTLE_MAX: i64 = 3;
/// Window for the per-address login throttle, seconds.
pub const LOGIN_THROTTLE_WINDOW: i64 = 15 * 60;

/// Like [`create_login_token`] but at most [`LOGIN_THROTTLE_MAX`] tokens per address per
/// [`LOGIN_THROTTLE_WINDOW`] (counted from `login_tokens` rows). `Ok(None)` = throttled, send nothing.
pub async fn create_login_token_throttled(db: &Db, email: &str) -> Result<Option<String>> {
    let norm = accounts::normalize_email(email)?;
    let since = time::now() - LOGIN_THROTTLE_WINDOW;
    let (n,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM login_tokens WHERE email = ? AND created_at > ?")
            .bind(&norm)
            .bind(since)
            .fetch_one(&db.write)
            .await?;
    if n >= LOGIN_THROTTLE_MAX {
        return Ok(None);
    }
    create_login_token(db, &norm).await.map(Some)
}

/// Is this raw token still usable? Does NOT consume it (safe for link scanners).
pub async fn peek_login_token(db: &Db, raw: &str) -> Result<bool> {
    let (n,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM login_tokens WHERE token_hash = ? AND used_at IS NULL AND expires_at > ?",
    )
    .bind(sha256_hex(raw.trim()))
    .bind(time::now())
    .fetch_one(&db.read)
    .await?;
    Ok(n > 0)
}

/// Single use. Creates the account on first login and stamps `last_login_at`.
pub async fn consume_login_token(db: &Db, raw: &str, admin_emails: &[String]) -> Result<Account> {
    consume_login_token_with_locale(db, raw, admin_emails, crate::Locale::default()).await
}

/// Like [`consume_login_token`]; a first login creates the account with `locale`.
pub async fn consume_login_token_with_locale(
    db: &Db,
    raw: &str,
    admin_emails: &[String],
    locale: crate::Locale,
) -> Result<Account> {
    let now = time::now();
    let row: Option<(String,)> = sqlx::query_as(
        "UPDATE login_tokens SET used_at = ? WHERE token_hash = ? AND used_at IS NULL AND expires_at > ?
         RETURNING email",
    )
    .bind(now)
    .bind(sha256_hex(raw.trim()))
    .bind(now)
    .fetch_optional(&db.write)
    .await?;
    let Some((email,)) = row else {
        return Err(Error::Unauthorized);
    };
    let account = accounts::find_or_create_with_locale(db, &email, admin_emails, locale).await?;
    Ok(sqlx::query_as::<_, Account>(
        "UPDATE accounts SET last_login_at = ? WHERE id = ? RETURNING *",
    )
    .bind(now)
    .bind(&account.id)
    .fetch_one(&db.write)
    .await?)
}

/// 30-day session. Returns (raw session id for the cookie, csrf token).
pub async fn create_session(db: &Db, account_id: &str) -> Result<(String, String)> {
    let raw = random_token(32);
    let csrf = random_token(16);
    let now = time::now();
    sqlx::query("DELETE FROM sessions WHERE expires_at < ?")
        .bind(now)
        .execute(&db.write)
        .await?;
    sqlx::query(
        "INSERT INTO sessions (id_hash, account_id, csrf, expires_at, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(sha256_hex(&raw))
    .bind(account_id)
    .bind(&csrf)
    .bind(now + SESSION_TTL)
    .bind(now)
    .execute(&db.write)
    .await?;
    Ok((raw, csrf))
}

pub async fn session(db: &Db, raw: &str) -> Result<(Account, String)> {
    let hash = sha256_hex(raw.trim());
    let row: Option<(String, String, i64)> =
        sqlx::query_as("SELECT account_id, csrf, expires_at FROM sessions WHERE id_hash = ?")
            .bind(&hash)
            .fetch_optional(&db.read)
            .await?;
    let Some((account_id, csrf, expires_at)) = row else {
        return Err(Error::Unauthorized);
    };
    if expires_at <= time::now() {
        let _ = sqlx::query("DELETE FROM sessions WHERE id_hash = ?")
            .bind(&hash)
            .execute(&db.write)
            .await;
        return Err(Error::Unauthorized);
    }
    let account = accounts::get(db, &account_id)
        .await
        .map_err(|_| Error::Unauthorized)?;
    Ok((account, csrf))
}

pub async fn delete_session(db: &Db, raw: &str) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE id_hash = ?")
        .bind(sha256_hex(raw.trim()))
        .execute(&db.write)
        .await?;
    Ok(())
}

/// Create an API key. Raw key format: `tular_{pk|sk|ak}_` + 32 base62 chars; returned once.
/// `pk`/`sk` need a site of this account; `ak` must not have one.
pub async fn create_key(
    db: &Db,
    account_id: &str,
    site_id: Option<&str>,
    kind: KeyKind,
    name: &str,
) -> Result<(ApiKeyInfo, String)> {
    match (kind, site_id) {
        (KeyKind::Ak, Some(_)) => {
            return Err(invalid(
                "site",
                "invalid_site",
                "account keys are not tied to a site",
            ));
        }
        (KeyKind::Pk | KeyKind::Sk, None) => {
            return Err(invalid("site", "site_required", "site keys need a site"));
        }
        (KeyKind::Pk | KeyKind::Sk, Some(sid)) => {
            let own: Option<(String,)> = sqlx::query_as(
                "SELECT id FROM sites WHERE id = ? AND account_id = ? AND archived_at IS NULL",
            )
            .bind(sid)
            .bind(account_id)
            .fetch_optional(&db.write)
            .await?;
            if own.is_none() {
                return Err(Error::NotFound);
            }
        }
        (KeyKind::Ak, None) => {}
    }
    let name = name.trim();
    if name.len() > 100 {
        return Err(invalid("name", "invalid_name", "name is too long"));
    }
    let raw = format!("tular_{}_{}", kind.as_str(), random_base62(32));
    let prefix: String = raw.chars().take(16).collect();
    let info = sqlx::query_as::<_, ApiKeyInfo>(
        "INSERT INTO api_keys (id, account_id, site_id, kind, name, prefix, key_hash, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         RETURNING id, account_id, site_id, kind, name, prefix, last_used_at, created_at, revoked_at",
    )
    .bind(new_id("key"))
    .bind(account_id)
    .bind(site_id)
    .bind(kind)
    .bind(name)
    .bind(prefix)
    .bind(sha256_hex(&raw))
    .bind(time::now())
    .fetch_one(&db.write)
    .await?;
    Ok((info, raw))
}

const KEY_COLS: &str =
    "id, account_id, site_id, kind, name, prefix, last_used_at, created_at, revoked_at";

/// Look up a key by its raw value. Updates `last_used_at` at most once per minute.
pub async fn authenticate_key(db: &Db, raw: &str) -> Result<Principal> {
    let hash = sha256_hex(raw.trim());
    let key = sqlx::query_as::<_, ApiKeyInfo>(sqlx::AssertSqlSafe(format!(
        "SELECT {KEY_COLS} FROM api_keys WHERE key_hash = ? AND revoked_at IS NULL"
    )))
    .bind(&hash)
    .fetch_optional(&db.read)
    .await?
    .ok_or(Error::Unauthorized)?;
    let account = accounts::get(db, &key.account_id)
        .await
        .map_err(|_| Error::Unauthorized)?;
    let now = time::now();
    let mut key = key;
    if key
        .last_used_at
        .is_none_or(|t| now - t >= LAST_USED_GRANULARITY)
    {
        sqlx::query("UPDATE api_keys SET last_used_at = ? WHERE id = ?")
            .bind(now)
            .bind(&key.id)
            .execute(&db.write)
            .await?;
        key.last_used_at = Some(now);
    }
    Ok(Principal::Key { account, key })
}

/// Active (non revoked) keys of the account, optionally of one site.
pub async fn list_keys(
    db: &Db,
    account_id: &str,
    site_id: Option<&str>,
) -> Result<Vec<ApiKeyInfo>> {
    Ok(sqlx::query_as::<_, ApiKeyInfo>(sqlx::AssertSqlSafe(format!(
        "SELECT {KEY_COLS} FROM api_keys
         WHERE account_id = ? AND revoked_at IS NULL AND (? IS NULL OR site_id = ?)
         ORDER BY created_at, id"
    )))
    .bind(account_id)
    .bind(site_id)
    .bind(site_id)
    .fetch_all(&db.read)
    .await?)
}

pub async fn revoke_key(db: &Db, account_id: &str, key_id: &str) -> Result<()> {
    let r = sqlx::query(
        "UPDATE api_keys SET revoked_at = ? WHERE id = ? AND account_id = ? AND revoked_at IS NULL",
    )
    .bind(time::now())
    .bind(key_id)
    .bind(account_id)
    .execute(&db.write)
    .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}
