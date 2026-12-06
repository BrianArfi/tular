//! Small shared helpers (not part of the public API).
use crate::types::RateType;
use sqlx::SqliteConnection;
use tular_core::{Actor, Result, money, time};

pub(crate) fn rate_str(t: RateType) -> &'static str {
    match t {
        RateType::Percent => "percent",
        RateType::Fixed => "fixed",
    }
}

/// Commission / discount of `value` (basis points or minor units) on `amount`.
pub(crate) fn rate(t: RateType, value: i64, amount: i64) -> i64 {
    match t {
        RateType::Percent => money::bp(amount, value),
        RateType::Fixed => value,
    }
}

/// Trim + lowercase; `None` for empty or obviously invalid addresses.
pub(crate) fn normalize_email(raw: &str) -> Option<String> {
    let e = raw.trim().to_lowercase();
    if e.len() < 3 || e.len() > 254 || !e.contains('@') || e.contains(char::is_whitespace) {
        return None;
    }
    Some(e)
}

/// Audit entry written on the caller's connection (the write pool has one connection,
/// so `audit::log` must not be called while a transaction is open).
pub(crate) async fn audit_tx(
    conn: &mut SqliteConnection,
    account_id: Option<&str>,
    site_id: Option<&str>,
    actor: &Actor,
    action: &str,
    target: Option<&str>,
    data: serde_json::Value,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO audit_log (account_id, site_id, actor, action, target, data, ts) VALUES (?,?,?,?,?,?,?)",
    )
    .bind(account_id)
    .bind(site_id)
    .bind(actor.as_str())
    .bind(action)
    .bind(target)
    .bind(data.to_string())
    .bind(time::now())
    .execute(conn)
    .await?;
    Ok(())
}

pub(crate) fn encode_cursor(ts: i64, id: &str) -> String {
    format!("{ts}:{id}")
}

pub(crate) fn decode_cursor(c: Option<&str>) -> Option<(i64, String)> {
    let c = c?;
    let (ts, id) = c.split_once(':')?;
    Some((ts.parse().ok()?, id.to_string()))
}

/// RFC 3986 percent-encoding of everything but unreserved characters.
pub(crate) fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// "Budi Santoso" -> "Bu***"; empty -> "***".
pub(crate) fn mask_name(name: &str) -> String {
    let head: String = name.trim().chars().take(2).collect();
    format!("{head}***")
}

/// Escape `%`, `_` and `\` for a `LIKE ... ESCAPE '\'` pattern.
pub(crate) fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(crate) const EMAIL_FOOTER: &str = "\n\n--\nDikirim lewat Tular, mesin promo + referral gratis buat website kamu: https://tular.brianarfi.com";

pub(crate) async fn load_site<'e, E: sqlx::SqliteExecutor<'e>>(
    ex: E,
    site_id: &str,
) -> Result<tular_core::Site> {
    Ok(
        sqlx::query_as::<_, tular_core::Site>("SELECT * FROM sites WHERE id = ?")
            .bind(site_id)
            .fetch_one(ex)
            .await?,
    )
}

pub(crate) async fn load_account<'e, E: sqlx::SqliteExecutor<'e>>(
    ex: E,
    account_id: &str,
) -> Result<tular_core::Account> {
    Ok(
        sqlx::query_as::<_, tular_core::Account>("SELECT * FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(ex)
            .await?,
    )
}
