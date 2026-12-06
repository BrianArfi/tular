//! Shared harness for the API and MCP integration tests.
#![allow(dead_code)]
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    Account, Config, Db, KeyKind, Plan, Site, SiteCtx, auth,
    mail::MemoryMailer,
    testing::{seed, test_config, test_db},
};
use tular_server::{AppState, router};

pub struct Env {
    pub app: Router,
    pub state: AppState,
    pub db: Db,
    pub mailer: Arc<MemoryMailer>,
    pub account: Account,
    pub site: Site,
    pub ctx: SiteCtx,
    pub ak: String,
    pub sk: String,
    pub pk: String,
    _dir: tempfile::TempDir,
}

pub async fn env_with(cfg: Config, plan: Plan) -> Env {
    let (db, dir) = test_db().await;
    let mailer = Arc::new(MemoryMailer::new());
    let secrets = Arc::new(cfg.secrets().unwrap());
    let state = AppState::new(db.clone(), Arc::new(cfg), secrets, mailer.clone()).unwrap();
    let (account, site, ctx) = seed(&db, plan).await;
    let (_, ak) = auth::create_key(&db, &account.id, None, KeyKind::Ak, "ak")
        .await
        .unwrap();
    let (_, sk) = auth::create_key(&db, &account.id, Some(&site.id), KeyKind::Sk, "sk")
        .await
        .unwrap();
    let (_, pk) = auth::create_key(&db, &account.id, Some(&site.id), KeyKind::Pk, "pk")
        .await
        .unwrap();
    Env {
        app: router::build(state.clone()),
        state,
        db,
        mailer,
        account,
        site,
        ctx,
        ak,
        sk,
        pk,
        _dir: dir,
    }
}

pub async fn env(plan: Plan) -> Env {
    env_with(test_config(), plan).await
}

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    pub fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("")
    }
}

pub async fn call(
    app: &Router,
    method: Method,
    path: &str,
    key: Option<&str>,
    extra: &[(&str, &str)],
    body: Option<Value>,
) -> Reply {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(k) = key {
        b = b.header(header::AUTHORIZATION, format!("Bearer {k}"));
    }
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    Reply {
        status,
        headers,
        body,
    }
}

impl Env {
    pub async fn get(&self, path: &str, key: &str) -> Reply {
        call(&self.app, Method::GET, path, Some(key), &[], None).await
    }
    pub async fn post(&self, path: &str, key: &str, body: Value) -> Reply {
        call(&self.app, Method::POST, path, Some(key), &[], Some(body)).await
    }
    pub async fn put(&self, path: &str, key: &str, body: Value) -> Reply {
        call(&self.app, Method::PUT, path, Some(key), &[], Some(body)).await
    }
    pub async fn patch(&self, path: &str, key: &str, body: Value) -> Reply {
        call(&self.app, Method::PATCH, path, Some(key), &[], Some(body)).await
    }
    pub async fn delete(&self, path: &str, key: &str) -> Reply {
        call(&self.app, Method::DELETE, path, Some(key), &[], None).await
    }
    /// Account key acting on the seeded site.
    pub async fn ak_get(&self, path: &str) -> Reply {
        call(
            &self.app,
            Method::GET,
            path,
            Some(&self.ak),
            &[("x-tular-site", &self.site.slug)],
            None,
        )
        .await
    }

    /// A second account with its own site, for tenant isolation tests.
    pub async fn other_tenant(&self) -> (Site, String) {
        let (acc, site, _) = seed(&self.db, Plan::Pro).await;
        let (_, sk) = auth::create_key(&self.db, &acc.id, Some(&site.id), KeyKind::Sk, "sk")
            .await
            .unwrap();
        (site, sk)
    }

    /// Create the early bird demo promo through the API and return its id.
    pub async fn early_bird(&self, slots: i64) -> String {
        let r = self
            .post(
                "/v1/promos",
                &self.sk,
                json!({
                    "name": "Early bird", "kind": "auto", "discount_type": "fixed_price",
                    "value": 199000, "slots_total": slots
                }),
            )
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
        r.body["id"].as_str().unwrap().to_string()
    }
}
