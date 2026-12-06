use crate::{Db, context::Actor, error::Result, time};

pub async fn log(
    db: &Db,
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
    .execute(&db.write)
    .await?;
    Ok(())
}
