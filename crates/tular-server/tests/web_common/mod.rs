//! Shared harness for the `web_*` integration tests (panel, portal, admin, redirect).
#![allow(dead_code)]
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, Response, StatusCode, header},
};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    Account, Config, Plan, Site, SiteCtx, accounts, auth,
    mail::MemoryMailer,
    sites,
    testing::{test_config, test_db},
};
use tular_server::{AppState, router};

pub struct H {
    pub app: Router,
    pub state: AppState,
    pub mailer: Arc<MemoryMailer>,
    pub _dir: tempfile::TempDir,
}

pub async fn harness_with(cfg: Config) -> H {
    let (db, dir) = test_db().await;
    let mailer = Arc::new(MemoryMailer::new());
    let secrets = Arc::new(cfg.secrets().unwrap());
    let state = AppState::new(db, Arc::new(cfg), secrets, mailer.clone()).unwrap();
    H {
        app: router::build(state.clone()),
        state,
        mailer,
        _dir: dir,
    }
}

pub async fn harness() -> H {
    harness_with(test_config()).await
}

/// A logged-in user: cookie header value and CSRF token.
#[derive(Clone)]
pub struct User {
    pub account: Account,
    pub cookie: String,
    pub csrf: String,
}

impl H {
    /// Account (onboarded) with a session, without going through email.
    pub async fn user(&self, email: &str, plan: Plan) -> User {
        let acc = accounts::find_or_create(&self.state.db, email, &self.state.cfg.admin_emails)
            .await
            .unwrap();
        let acc = accounts::set_plan(&self.state.db, &acc.id, plan)
            .await
            .unwrap();
        let acc = accounts::update_profile(&self.state.db, &acc.id, "Tester", "", false)
            .await
            .unwrap();
        self.session_for(acc).await
    }

    pub async fn session_for(&self, account: Account) -> User {
        let (raw, csrf) = auth::create_session(&self.state.db, &account.id)
            .await
            .unwrap();
        User {
            account,
            cookie: format!("tular_s={raw}"),
            csrf,
        }
    }

    pub async fn site_for(&self, u: &User, name: &str) -> (Site, SiteCtx) {
        let site = sites::create(
            &self.state.db,
            &self.state.cfg,
            &u.account,
            sites::NewSite {
                name: name.into(),
                url: "https://shop.example.com".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let ctx = SiteCtx {
            site: site.clone(),
            account: u.account.clone(),
            actor: tular_core::Actor::User(u.account.id.clone()),
            key_kind: None,
        };
        (site, ctx)
    }

    pub async fn send(&self, req: Request<Body>) -> Response<Body> {
        self.app.clone().oneshot(req).await.unwrap()
    }

    pub async fn get(&self, path: &str, u: Option<&User>) -> Response<Body> {
        let mut b = Request::builder().uri(path);
        if let Some(u) = u {
            b = b.header(header::COOKIE, &u.cookie);
        } else {
            // Anonymous requests default to Indonesian so the older tests keep their strings.
            b = b.header(header::ACCEPT_LANGUAGE, "id");
        }
        self.send(b.body(Body::empty()).unwrap()).await
    }

    /// POST a form. `csrf` is added as `_csrf` when given.
    pub async fn post(
        &self,
        path: &str,
        u: Option<&User>,
        csrf: Option<&str>,
        fields: &[(&str, &str)],
    ) -> Response<Body> {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        if let Some(c) = csrf {
            ser.append_pair("_csrf", c);
        }
        for (k, v) in fields {
            ser.append_pair(k, v);
        }
        let mut b = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(u) = u {
            b = b.header(header::COOKIE, &u.cookie);
        } else {
            // Anonymous requests default to Indonesian so the older tests keep their strings.
            b = b.header(header::ACCEPT_LANGUAGE, "id");
        }
        self.send(b.body(Body::from(ser.finish())).unwrap()).await
    }

    /// POST as a logged-in user with their own CSRF token.
    pub async fn post_as(&self, path: &str, u: &User, fields: &[(&str, &str)]) -> Response<Body> {
        self.post(path, Some(u), Some(&u.csrf), fields).await
    }
}

pub async fn body(res: Response<Body>) -> String {
    String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

pub fn location(res: &Response<Body>) -> String {
    res.headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

pub fn status(res: &Response<Body>) -> StatusCode {
    res.status()
}

/// Pull the value of a hidden `_csrf` input out of an HTML page.
pub fn csrf_in(html: &str) -> String {
    let i = html
        .find("name=\"_csrf\" value=\"")
        .expect("page has a csrf field")
        + "name=\"_csrf\" value=\"".len();
    html[i..].split('"').next().unwrap().to_string()
}
