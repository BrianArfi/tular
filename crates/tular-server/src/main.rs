use anyhow::{Context, anyhow, bail};
use clap::{Parser, Subcommand};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tular_core::{Account, Config, Db, KeyKind, Plan, accounts, auth, mail, sites};
use tular_server::{AppState, router};

#[derive(Parser)]
#[command(name = "tular", version, about = "Tular: promo and referral engine")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run migrations, start the worker and serve HTTP.
    Serve,
    /// Run database migrations and exit.
    Migrate,
    /// Print a fresh TULAR_SECRET_KEY.
    GenSecret,
    /// GET /healthz on the configured bind address; exit code 0 when healthy.
    Healthcheck,
    /// Operator commands.
    Admin {
        #[command(subcommand)]
        cmd: AdminCmd,
    },
    /// Blog engine (needs TULAR_BLOG_DIR): plan, generate, gate, schedule, status.
    Blog {
        #[command(subcommand)]
        cmd: tular_server::blog::cli::BlogCmd,
    },
    /// Copy the database to a file (VACUUM INTO).
    Backup {
        #[arg(long)]
        out: String,
    },
}

#[derive(Subcommand)]
enum AdminCmd {
    CreateAccount {
        #[arg(long)]
        email: String,
        #[arg(long, default_value = "")]
        name: String,
        #[arg(long, default_value = "free")]
        plan: String,
    },
    SetPlan {
        #[arg(long)]
        email: String,
        #[arg(long)]
        plan: String,
    },
    /// Create an API key and print it (shown once).
    CreateKey {
        #[arg(long)]
        email: String,
        /// ak, sk or pk
        #[arg(long)]
        kind: String,
        /// Site slug, required for pk and sk.
        #[arg(long)]
        site: Option<String>,
    },
    /// Print a one-time magic login link.
    LoginLink {
        #[arg(long)]
        email: String,
    },
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    init_tracing();
    match cli.cmd {
        Cmd::GenSecret => {
            println!("{}", tular_core::crypto::random_token(32));
            Ok(())
        }
        Cmd::Healthcheck => healthcheck().await,
        Cmd::Migrate => {
            let cfg = Config::from_env()?;
            let db = Db::open(&cfg.database).await?;
            db.migrate().await?;
            println!("migrations applied to {}", cfg.database);
            Ok(())
        }
        Cmd::Serve => serve().await,
        Cmd::Admin { cmd } => admin(cmd).await,
        Cmd::Backup { out } => backup(&out).await,
        Cmd::Blog { cmd } => {
            let (cfg, db) = open_db().await?;
            let blog = tular_server::blog::BlogCfg::from_env()?;
            let code = tular_server::blog::cli::run(cmd, db, blog, &cfg.base_url).await?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
    }
}

async fn open_db() -> anyhow::Result<(Config, Db)> {
    let cfg = Config::from_env()?;
    let db = Db::open(&cfg.database).await?;
    db.migrate().await?;
    Ok((cfg, db))
}

async fn serve() -> anyhow::Result<()> {
    let mut cfg = Config::from_env()?;
    // Selfhost without TULAR_SECRET_KEY: load or create <database dir>/secret.key.
    bootstrap_secret(&mut cfg)?;
    // Fails with a hint to run `tular gen-secret` when TULAR_SECRET_KEY is missing.
    let secrets = Arc::new(cfg.secrets()?);
    let db = Db::open(&cfg.database).await?;
    db.migrate().await?;
    let cfg = Arc::new(cfg);
    let mailer = mail::from_config(&cfg);
    if cfg.mode == tular_core::config::Mode::Hosted && cfg.smtp_url.is_none() {
        tracing::warn!(
            "hosted mode without TULAR_SMTP_URL: login links are written to the log, anyone who can read the log can sign in as any user"
        );
    }
    let state = AppState::new(db.clone(), cfg.clone(), secrets.clone(), mailer.clone())?
        .with_blog(tular_server::blog::BlogCfg::from_env()?);

    let shutdown = CancellationToken::new();
    let worker = tokio::spawn(tular_referral::worker::run(
        db,
        cfg.clone(),
        secrets,
        mailer,
        shutdown.clone(),
    ));

    let app = router::build(state);
    let addr: SocketAddr = cfg
        .bind
        .parse()
        .with_context(|| format!("TULAR_BIND is not a socket address: {}", cfg.bind))?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("cannot bind {addr}"))?;
    tracing::info!(
        "tular {} listening on http://{addr}",
        env!("CARGO_PKG_VERSION")
    );

    let stop = shutdown.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        wait_for_signal().await;
        tracing::info!("shutting down");
        stop.cancel();
    })
    .await?;

    shutdown.cancel();
    if tokio::time::timeout(Duration::from_secs(10), worker)
        .await
        .is_err()
    {
        tracing::warn!("worker did not stop within 10s");
    }
    Ok(())
}

/// Self-host convenience: when `TULAR_SECRET_KEY` is unset (selfhost mode only), read the key
/// from `secret.key` next to the database file, creating it (random, mode 0600) on first start.
/// Logs where the key lives, never the value. Hosted mode is left alone and still requires the env var.
fn bootstrap_secret(cfg: &mut Config) -> anyhow::Result<()> {
    use std::io::Write;
    if cfg.secret_key.is_some() || cfg.mode != tular_core::config::Mode::Selfhost {
        return Ok(());
    }
    let dir = match std::path::Path::new(&cfg.database).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    let path = dir.join("secret.key");
    let read = |p: &std::path::Path| -> anyhow::Result<Option<String>> {
        match std::fs::read_to_string(p) {
            Ok(s) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
            Ok(_) => bail!(
                "{} is empty; delete it or set TULAR_SECRET_KEY",
                p.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", p.display())),
        }
    };
    if let Some(key) = read(&path)? {
        tracing::info!(
            "TULAR_SECRET_KEY not set; using the key in {}",
            path.display()
        );
        cfg.secret_key = Some(key);
        return Ok(());
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let key = tular_core::crypto::random_token(32);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    match opts.open(&path) {
        Ok(mut f) => {
            f.write_all(key.as_bytes())
                .with_context(|| format!("cannot write {}", path.display()))?;
            tracing::info!(
                "TULAR_SECRET_KEY not set; generated a new key in {} (back this file up with the database)",
                path.display()
            );
            cfg.secret_key = Some(key);
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            cfg.secret_key = read(&path)?;
        }
        Err(e) => return Err(e).with_context(|| format!("cannot create {}", path.display())),
    }
    Ok(())
}

async fn wait_for_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = ctrl_c => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => ctrl_c.await,
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}

async fn healthcheck() -> anyhow::Result<()> {
    let cfg = Config::from_env()?;
    let addr: SocketAddr = cfg
        .bind
        .parse()
        .context("TULAR_BIND is not a socket address")?;
    let host = if addr.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else if addr.is_ipv6() {
        format!("[{}]", addr.ip())
    } else {
        addr.ip().to_string()
    };
    let url = format!("http://{host}:{}/healthz", addr.port());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let res = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    if !res.status().is_success() {
        bail!("healthz returned {}", res.status());
    }
    Ok(())
}

async fn account_by_email(db: &Db, email: &str) -> anyhow::Result<Account> {
    let email = accounts::normalize_email(email).map_err(|e| anyhow!("{e}"))?;
    sqlx::query_as::<_, Account>("SELECT * FROM accounts WHERE email = ?")
        .bind(&email)
        .fetch_optional(&db.read)
        .await?
        .ok_or_else(|| {
            anyhow!("no account with email {email}; run `tular admin create-account` first")
        })
}

async fn admin(cmd: AdminCmd) -> anyhow::Result<()> {
    let (cfg, db) = open_db().await?;
    match cmd {
        AdminCmd::CreateAccount { email, name, plan } => {
            let plan: Plan = plan.parse().map_err(|e| anyhow!("{e}"))?;
            let acc = accounts::find_or_create(&db, &email, &cfg.admin_emails)
                .await
                .map_err(|e| anyhow!("{e}"))?;
            if !name.trim().is_empty() {
                sqlx::query("UPDATE accounts SET name = ? WHERE id = ?")
                    .bind(name.trim())
                    .bind(&acc.id)
                    .execute(&db.write)
                    .await?;
            }
            let acc = accounts::set_plan(&db, &acc.id, plan)
                .await
                .map_err(|e| anyhow!("{e}"))?;
            println!("{} {} plan={}", acc.id, acc.email, acc.plan.as_str());
        }
        AdminCmd::SetPlan { email, plan } => {
            let plan: Plan = plan.parse().map_err(|e| anyhow!("{e}"))?;
            let acc = account_by_email(&db, &email).await?;
            let acc = accounts::set_plan(&db, &acc.id, plan)
                .await
                .map_err(|e| anyhow!("{e}"))?;
            println!("{} plan={}", acc.email, acc.plan.as_str());
        }
        AdminCmd::CreateKey { email, kind, site } => {
            let kind = match kind.trim().to_ascii_lowercase().as_str() {
                "ak" => KeyKind::Ak,
                "sk" => KeyKind::Sk,
                "pk" => KeyKind::Pk,
                other => bail!("kind must be ak, sk or pk, got {other}"),
            };
            let acc = account_by_email(&db, &email).await?;
            let site_id = match (kind, site) {
                (KeyKind::Ak, _) => None,
                (_, Some(s)) => Some(
                    sites::resolve(&db, &acc, &s)
                        .await
                        .map_err(|e| anyhow!("site {s}: {e}"))?
                        .id,
                ),
                (_, None) => bail!("--site is required for pk and sk keys"),
            };
            let (_info, raw) = auth::create_key(&db, &acc.id, site_id.as_deref(), kind, "cli")
                .await
                .map_err(|e| anyhow!("{e}"))?;
            println!("{raw}");
        }
        AdminCmd::LoginLink { email } => {
            let raw = auth::create_login_token(&db, &email)
                .await
                .map_err(|e| anyhow!("{e}"))?;
            println!("{}/auth/verify?t={raw}", cfg.base_url);
        }
    }
    Ok(())
}

async fn backup(out: &str) -> anyhow::Result<()> {
    let (_cfg, db) = open_db().await?;
    if std::path::Path::new(out).exists() {
        bail!("{out} already exists; refusing to overwrite");
    }
    sqlx::query("VACUUM INTO ?")
        .bind(out)
        .execute(&db.write)
        .await
        .context("VACUUM INTO failed")?;
    println!("backup written to {out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(dir: &std::path::Path, mode: &str, key: Option<&str>) -> Config {
        let db = dir.join("tular.db").display().to_string();
        Config::from_lookup(|k| match k {
            "TULAR_DATABASE" => Some(db.clone()),
            "TULAR_MODE" => Some(mode.to_string()),
            "TULAR_SECRET_KEY" => key.map(str::to_string),
            _ => None,
        })
        .unwrap()
    }

    #[test]
    fn creates_then_reuses_key_file() {
        let d = tempfile::tempdir().unwrap();
        let mut c = cfg(d.path(), "selfhost", None);
        bootstrap_secret(&mut c).unwrap();
        let k1 = c.secret_key.clone().unwrap();
        assert!(c.secrets().is_ok());
        let file = d.path().join("secret.key");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), k1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600);
        }
        let mut c2 = cfg(d.path(), "selfhost", None);
        bootstrap_secret(&mut c2).unwrap();
        assert_eq!(c2.secret_key.unwrap(), k1);
    }

    #[test]
    fn env_key_wins_and_writes_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut c = cfg(d.path(), "selfhost", Some("from-env"));
        bootstrap_secret(&mut c).unwrap();
        assert_eq!(c.secret_key.as_deref(), Some("from-env"));
        assert!(!d.path().join("secret.key").exists());
    }

    #[test]
    fn hosted_never_bootstraps() {
        let d = tempfile::tempdir().unwrap();
        let mut c = cfg(d.path(), "hosted", None);
        bootstrap_secret(&mut c).unwrap();
        assert!(c.secret_key.is_none());
        assert!(c.secrets().is_err());
        assert!(!d.path().join("secret.key").exists());
    }

    #[test]
    fn empty_key_file_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("secret.key"),
            "  
",
        )
        .unwrap();
        let mut c = cfg(d.path(), "selfhost", None);
        assert!(bootstrap_secret(&mut c).is_err());
    }
}
