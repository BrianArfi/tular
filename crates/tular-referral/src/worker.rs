#![allow(unused_variables)]
use crate::types::TickReport;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tular_core::{Config, Db, Result, Secrets, mail::Mailer};

/// Background loop. Stub: sleeps until `shutdown` is cancelled. F2 referral replaces the body
/// with: jobs every 2 s via `tick`, periodic tasks every 60 s.
pub async fn run(
    db: Db,
    cfg: Arc<Config>,
    secrets: Arc<Secrets>,
    mailer: Arc<dyn Mailer>,
    shutdown: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}

/// One testable pass: due jobs, `commissions::approve_due`, `pricing::release_expired`,
/// `jobs::requeue_stale`.
pub async fn tick(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    mailer: &dyn Mailer,
    http: &reqwest::Client,
    now: i64,
) -> Result<TickReport> {
    todo!("F2 referral")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tular_core::{
        mail::LogMailer,
        testing::{test_config, test_db},
    };

    #[tokio::test]
    async fn run_stops_on_shutdown() {
        let (db, _d) = test_db().await;
        let cfg = Arc::new(test_config());
        let secrets = Arc::new(cfg.secrets().unwrap());
        let token = CancellationToken::new();
        let handle = tokio::spawn(run(db, cfg, secrets, Arc::new(LogMailer), token.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!handle.is_finished());
        token.cancel();
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("worker stops promptly")
            .unwrap();
    }
}
