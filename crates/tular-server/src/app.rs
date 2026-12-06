use std::{sync::Arc, time::Duration};
use tular_core::{Config, Db, Secrets, mail::Mailer};

/// Shared application state, cloned into every handler.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub cfg: Arc<Config>,
    pub secrets: Arc<Secrets>,
    pub mailer: Arc<dyn Mailer>,
    pub http: reqwest::Client,
    /// Blog settings; `None` = blog off (all blog routes 404).
    pub blog: Option<Arc<crate::blog::BlogCfg>>,
}

impl AppState {
    pub fn new(
        db: Db,
        cfg: Arc<Config>,
        secrets: Arc<Secrets>,
        mailer: Arc<dyn Mailer>,
    ) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .user_agent(concat!("tular/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            db,
            cfg,
            secrets,
            mailer,
            http,
            blog: None,
        })
    }

    /// Turn the blog on (or off) for this state.
    pub fn with_blog(mut self, blog: Option<crate::blog::BlogCfg>) -> Self {
        self.blog = blog.map(Arc::new);
        self
    }
}
