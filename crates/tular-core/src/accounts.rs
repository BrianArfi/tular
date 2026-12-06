use crate::{
    Account, Config, Db, Locale, Plan,
    error::{Error, Result, invalid},
    ids::new_id,
    models::AccountSummary,
    phone, time,
};

pub fn normalize_email(email: &str) -> Result<String> {
    let e = email.trim().to_lowercase();
    let ok = e.len() <= 254
        && e.matches('@').count() == 1
        && !e.starts_with('@')
        && !e.ends_with('@')
        && e.split('@')
            .nth(1)
            .is_some_and(|d| d.contains('.') && !d.ends_with('.'))
        && !e.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok {
        return Err(invalid("email", "invalid_email", "invalid email address"));
    }
    Ok(e)
}

/// Find the account by email or create it (plan free). Admin emails get `is_admin`.
pub async fn find_or_create(db: &Db, email: &str, admin_emails: &[String]) -> Result<Account> {
    find_or_create_with_locale(db, email, admin_emails, Locale::default()).await
}

/// Like [`find_or_create`]; a new account gets `locale` (an existing one keeps its own).
/// The auth flow passes `Locale::negotiate(Accept-Language)`.
pub async fn find_or_create_with_locale(
    db: &Db,
    email: &str,
    admin_emails: &[String],
    locale: Locale,
) -> Result<Account> {
    let email = normalize_email(email)?;
    let is_admin = admin_emails.iter().any(|a| a.eq_ignore_ascii_case(&email));
    sqlx::query(
        "INSERT INTO accounts (id, email, is_admin, created_at, locale) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (email) DO NOTHING",
    )
    .bind(new_id("acc"))
    .bind(&email)
    .bind(is_admin)
    .bind(time::now())
    .bind(locale)
    .execute(&db.write)
    .await?;
    if is_admin {
        sqlx::query("UPDATE accounts SET is_admin = 1 WHERE email = ? AND is_admin = 0")
            .bind(&email)
            .execute(&db.write)
            .await?;
    }
    Ok(
        sqlx::query_as::<_, Account>("SELECT * FROM accounts WHERE email = ?")
            .bind(&email)
            .fetch_one(&db.write)
            .await?,
    )
}

pub async fn get(db: &Db, id: &str) -> Result<Account> {
    Ok(
        sqlx::query_as::<_, Account>("SELECT * FROM accounts WHERE id = ?")
            .bind(id)
            .fetch_one(&db.read)
            .await?,
    )
}

/// Sets name, WhatsApp (normalized), marketing consent and `onboarded = 1`.
pub async fn update_profile(
    db: &Db,
    id: &str,
    name: &str,
    wa: &str,
    marketing_consent: bool,
) -> Result<Account> {
    let name = name.trim();
    if name.len() > 120 {
        return Err(invalid("name", "invalid_name", "name is too long"));
    }
    let wa = if wa.trim().is_empty() {
        String::new()
    } else {
        phone::normalize(wa)
            .ok_or_else(|| invalid("wa", "invalid_phone", "invalid WhatsApp number"))?
    };
    Ok(sqlx::query_as::<_, Account>(
        "UPDATE accounts SET name = ?, wa = ?, marketing_consent = ?, onboarded = 1 WHERE id = ? RETURNING *",
    )
    .bind(name)
    .bind(wa)
    .bind(marketing_consent)
    .bind(id)
    .fetch_one(&db.write)
    .await?)
}

/// Panel and account email language.
pub async fn set_locale(db: &Db, id: &str, locale: Locale) -> Result<Account> {
    Ok(
        sqlx::query_as::<_, Account>("UPDATE accounts SET locale = ? WHERE id = ? RETURNING *")
            .bind(locale)
            .bind(id)
            .fetch_one(&db.write)
            .await?,
    )
}

pub async fn set_plan(db: &Db, id_or_email: &str, plan: Plan) -> Result<Account> {
    Ok(sqlx::query_as::<_, Account>(
        "UPDATE accounts SET plan = ? WHERE id = ? OR email = ? COLLATE NOCASE RETURNING *",
    )
    .bind(plan)
    .bind(id_or_email.trim())
    .bind(id_or_email.trim())
    .fetch_one(&db.write)
    .await?)
}

/// Admin listing: account + number of sites + conversions in the last 30 days.
pub async fn list_all(db: &Db, limit: i64, offset: i64) -> Result<Vec<AccountSummary>> {
    let since = time::now() - 30 * 86_400;
    Ok(sqlx::query_as::<_, AccountSummary>(
        "SELECT a.id, a.email, a.name, a.wa, a.plan, a.is_admin, a.marketing_consent, a.onboarded,
                a.created_at, a.last_login_at,
                (SELECT COUNT(*) FROM sites s WHERE s.account_id = a.id AND s.archived_at IS NULL) AS sites,
                (SELECT COUNT(*) FROM conversions c JOIN sites s ON s.id = c.site_id
                  WHERE s.account_id = a.id AND c.created_at >= ?) AS conversions_30d
         FROM accounts a ORDER BY a.created_at DESC, a.id LIMIT ? OFFSET ?",
    )
    .bind(since)
    .bind(limit.clamp(1, 1000))
    .bind(offset.max(0))
    .fetch_all(&db.read)
    .await?)
}

const SITE_SCOPE: &str = "site_id IN (SELECT id FROM sites WHERE account_id = ?)";

async fn rows_json(
    db: &Db,
    table: &str,
    filter: &str,
    exclude: &[&str],
    account_id: &str,
) -> Result<serde_json::Value> {
    // `table`, `filter` and `exclude` are constants from this module, never user input.
    let cols: Vec<(String,)> = sqlx::query_as("SELECT name FROM pragma_table_info(?)")
        .bind(table)
        .fetch_all(&db.read)
        .await?;
    let obj = cols
        .iter()
        .map(|c| c.0.as_str())
        .filter(|c| !exclude.contains(c))
        .map(|c| format!("'{c}', {c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT COALESCE(json_group_array(json_object({obj})), '[]') FROM {table} WHERE {filter}"
    );
    let (s,): (String,) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(account_id)
        .fetch_one(&db.read)
        .await?;
    Ok(serde_json::from_str(&s)?)
}

/// Everything the account owns, without secrets (token hashes, encrypted payout details, webhook secrets).
pub async fn export_json(db: &Db, id: &str) -> Result<serde_json::Value> {
    let account = get(db, id).await?;
    let acc = "account_id = ?";
    let mut out = serde_json::Map::new();
    out.insert("account".into(), serde_json::to_value(&account)?);
    out.insert(
        "sites".into(),
        rows_json(db, "sites", acc, &["smtp_url_enc"], id).await?,
    );
    out.insert(
        "api_keys".into(),
        rows_json(db, "api_keys", acc, &["key_hash"], id).await?,
    );
    for t in [
        "products",
        "promos",
        "customers",
        "programs",
        "codes",
        "conversions",
        "commissions",
        "message_templates",
    ] {
        out.insert(t.into(), rows_json(db, t, SITE_SCOPE, &[], id).await?);
    }
    out.insert(
        "affiliates".into(),
        rows_json(
            db,
            "affiliates",
            SITE_SCOPE,
            &["portal_token_hash", "payout_details_enc"],
            id,
        )
        .await?,
    );
    out.insert(
        "payouts".into(),
        rows_json(db, "payouts", SITE_SCOPE, &["destination_enc"], id).await?,
    );
    out.insert(
        "webhooks".into(),
        rows_json(db, "webhooks", SITE_SCOPE, &["secret_enc"], id).await?,
    );
    let (clicks,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM clicks WHERE {SITE_SCOPE}"
    )))
    .bind(id)
    .fetch_one(&db.read)
    .await?;
    out.insert("clicks_count".into(), clicks.into());
    out.insert("exported_at".into(), time::to_rfc3339(time::now()).into());
    Ok(serde_json::Value::Object(out))
}

/// Hard delete of the account and everything it owns (FK cascade), plus its jobs and audit rows.
pub async fn delete(db: &Db, id: &str) -> Result<()> {
    let mut tx = db.write.begin().await?;
    let exists: Option<(String,)> = sqlx::query_as("SELECT id FROM accounts WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    if exists.is_none() {
        return Err(Error::NotFound);
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM jobs WHERE {SITE_SCOPE}"
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM audit_log WHERE account_id = ? OR {SITE_SCOPE}"
    )))
    .bind(id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub fn effective_plan(account: &Account, cfg: &Config) -> Plan {
    if cfg.is_hosted() {
        account.plan
    } else {
        Plan::Selfhost
    }
}
