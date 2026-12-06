use anyhow::Context;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{path::Path, time::Duration};

/// Two pools over one SQLite file. All writes go through `write` (max 1 connection),
/// which serializes writers in-process. `read` is for SELECTs only.
#[derive(Clone, Debug)]
pub struct Db {
    pub read: SqlitePool,
    pub write: SqlitePool,
}

fn options(path: &str) -> anyhow::Result<SqliteConnectOptions> {
    Ok(SqliteConnectOptions::new()
        .filename(path)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_millis(5000))
        .synchronous(SqliteSynchronous::Normal))
}

impl Db {
    pub async fn open(path: &str) -> anyhow::Result<Db> {
        if let Some(parent) = Path::new(path).parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("cannot create database directory {}", parent.display())
            })?;
        }
        let write = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(30))
            .connect_with(options(path)?.create_if_missing(true))
            .await
            .with_context(|| format!("cannot open database {path}"))?;
        let read = SqlitePoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(30))
            .connect_with(options(path)?.create_if_missing(false).read_only(true))
            .await
            .with_context(|| format!("cannot open database {path} for reading"))?;
        Ok(Db { read, write })
    }

    pub async fn migrate(&self) -> anyhow::Result<()> {
        sqlx::migrate!("./migrations")
            .run(&self.write)
            .await
            .context("database migration failed")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::test_db;

    #[tokio::test]
    async fn migrations_apply_and_pragmas_hold() {
        let (db, _dir) = test_db().await;
        let tables: Vec<(String,)> =
            sqlx::query_as("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '\\_sqlx%' ESCAPE '\\'")
                .fetch_all(&db.read)
                .await
                .unwrap();
        let names: Vec<&str> = tables.iter().map(|t| t.0.as_str()).collect();
        for want in [
            "accounts",
            "login_tokens",
            "sessions",
            "sites",
            "api_keys",
            "products",
            "promos",
            "customers",
            "programs",
            "affiliates",
            "codes",
            "clicks",
            "quotes",
            "quote_promos",
            "conversions",
            "conversion_promos",
            "payouts",
            "commissions",
            "message_templates",
            "webhooks",
            "jobs",
            "audit_log",
        ] {
            assert!(names.contains(&want), "missing table {want}");
        }
        let (fk,): (i64,) = sqlx::query_as("PRAGMA foreign_keys")
            .fetch_one(&db.write)
            .await
            .unwrap();
        assert_eq!(fk, 1);
        let (mode,): (String,) = sqlx::query_as("PRAGMA journal_mode")
            .fetch_one(&db.write)
            .await
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        // migrate twice is a no-op
        db.migrate().await.unwrap();
        // writes through the read pool are rejected
        assert!(
            sqlx::query("DELETE FROM accounts")
                .execute(&db.read)
                .await
                .is_err()
        );
    }
}
