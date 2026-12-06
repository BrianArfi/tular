use axum::{
    Json, Router,
    body::{Body, to_bytes},
    http::{Method, Request, Response, StatusCode, header},
    routing::get,
};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    Config, KeyKind, Plan, auth,
    mail::MemoryMailer,
    testing::{seed, test_config, test_db},
};
use tular_server::{
    AppState,
    api::extract::{AccountKey, PublicSite, SecretSite},
    router,
};

struct H {
    app: Router,
    state: AppState,
    mailer: Arc<MemoryMailer>,
    _dir: tempfile::TempDir,
}

async fn harness_with(cfg: Config) -> H {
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

async fn harness() -> H {
    harness_with(test_config()).await
}

async fn send(app: &Router, req: Request<Body>) -> Response<Body> {
    app.clone().oneshot(req).await.unwrap()
}

async fn text(res: Response<Body>) -> String {
    String::from_utf8(
        to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

fn get_req(uri: &str) -> Request<Body> {
    Request::builder()
        .header(header::ACCEPT_LANGUAGE, "id")
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

fn form_post(uri: &str, body: &str, extra: &[(&str, &str)]) -> Request<Body> {
    let mut b = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::ACCEPT_LANGUAGE, "id")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

fn header_of(res: &Response<Body>, name: &str) -> String {
    res.headers()
        .get(name)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

/// Open the emailed link (GET shows a confirm page, consumes nothing), then press the
/// button (POST) like a person would. Returns the POST response.
async fn press_login_link(h: &H, link: &str) -> Response<Body> {
    let path = link.strip_prefix("http://localhost:8080").unwrap_or(link);
    let res = send(&h.app, get_req(path)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(text(res).await.contains("Masuk ke Tular"));
    let token = path.split("t=").nth(1).unwrap();
    send(
        &h.app,
        form_post("/auth/verify", &format!("t={token}"), &[]),
    )
    .await
}

/// Run the magic-link flow and return (raw session cookie value, csrf).
async fn login(h: &H, email: &str) -> (String, String) {
    let res = send(&h.app, form_post("/login", &format!("email={email}"), &[])).await;
    assert_eq!(res.status(), StatusCode::OK);
    let mails = h.mailer.take();
    assert_eq!(mails.len(), 1);
    let link = mails[0]
        .text
        .lines()
        .find(|l| l.contains("/auth/verify?t="))
        .unwrap()
        .trim()
        .to_string();
    let res = press_login_link(h, &link).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let raw = cookie
        .strip_prefix("tular_s=")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let (_acc, csrf) = auth::session(&h.state.db, &raw).await.unwrap();
    (raw, csrf)
}

#[tokio::test]
async fn healthz_ok() {
    let h = harness().await;
    let res = send(&h.app, get_req("/healthz")).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().contains_key("x-request-id"));
    let v: serde_json::Value = serde_json::from_str(&text(res).await).unwrap();
    assert_eq!(v["ok"], true);
    assert!(v["version"].is_string());
}

#[tokio::test]
async fn login_flow_end_to_end() {
    let h = harness().await;
    let res = send(&h.app, get_req("/login")).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(text(res).await.contains("Masuk ke Tular"));

    let res = send(&h.app, form_post("/login", "email=Budi%40example.com", &[])).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(text(res).await.contains("Cek email kamu"));
    let mails = h.mailer.take();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].to, "Budi@example.com");
    let link = mails[0]
        .text
        .lines()
        .find(|l| l.starts_with("http://localhost:8080/auth/verify?t="))
        .expect("link in mail")
        .trim()
        .to_string();
    let path = link
        .strip_prefix("http://localhost:8080")
        .unwrap()
        .to_string();

    let res = press_login_link(&h, &path).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(header_of(&res, "location"), "/onboarding");
    let cookie = header_of(&res, "set-cookie");
    assert!(cookie.starts_with("tular_s="));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(!cookie.contains("Secure"), "http base url: no Secure flag");
    let raw = cookie
        .strip_prefix("tular_s=")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // the link is single use
    let res = send(&h.app, get_req(&path)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(text(res).await.contains("Minta link masuk baru"));
    let token = path.split("t=").nth(1).unwrap();
    let res = send(
        &h.app,
        form_post("/auth/verify", &format!("t={token}"), &[]),
    )
    .await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(text(res).await.contains("/login"));

    // logged in: /login bounces to the panel
    let res = send(
        &h.app,
        Request::builder()
            .uri("/login")
            .header(header::COOKIE, format!("tular_s={raw}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(header_of(&res, "location"), "/panel");

    // logout with the CSRF header
    let (_acc, csrf) = auth::session(&h.state.db, &raw).await.unwrap();
    let res = send(
        &h.app,
        form_post(
            "/logout",
            "",
            &[
                ("cookie", &format!("tular_s={raw}")),
                ("x-csrf-token", &csrf),
            ],
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(header_of(&res, "location"), "/login");
    assert!(header_of(&res, "set-cookie").contains("Max-Age=0"));
    assert!(auth::session(&h.state.db, &raw).await.is_err());
}

#[tokio::test]
async fn login_never_reveals_anything() {
    let h = harness().await;
    let res = send(&h.app, form_post("/login", "email=not-an-email", &[])).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(text(res).await.contains("Cek email kamu"));
    assert!(h.mailer.take().is_empty());
    let res = send(&h.app, get_req("/auth/verify?t=bogus")).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(text(res).await.contains("/login"));
}

#[tokio::test]
async fn post_without_csrf_is_rejected() {
    let h = harness().await;
    let (raw, csrf) = login(&h, "csrf%40example.com").await;
    let cookie = format!("tular_s={raw}");

    // no token
    let res = send(&h.app, form_post("/logout", "", &[("cookie", &cookie)])).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    // wrong token
    let res = send(
        &h.app,
        form_post("/logout", "_csrf=nope", &[("cookie", &cookie)]),
    )
    .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert!(
        auth::session(&h.state.db, &raw).await.is_ok(),
        "session survived"
    );
    // anonymous: redirect to login
    let res = send(&h.app, form_post("/logout", "", &[])).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(header_of(&res, "location"), "/login");
    // hidden field works
    let res = send(
        &h.app,
        form_post("/logout", &format!("_csrf={csrf}"), &[("cookie", &cookie)]),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(auth::session(&h.state.db, &raw).await.is_err());
}

async fn whoami_public(PublicSite(c): PublicSite) -> Json<serde_json::Value> {
    Json(serde_json::json!({"site": c.site.slug, "kind": c.key_kind.map(|k| k.as_str())}))
}
async fn whoami_secret(SecretSite(c): SecretSite) -> Json<serde_json::Value> {
    Json(serde_json::json!({"site": c.site.slug, "kind": c.key_kind.map(|k| k.as_str())}))
}
async fn whoami_account(AccountKey(c): AccountKey) -> Json<serde_json::Value> {
    Json(serde_json::json!({"account": c.account.id}))
}

fn key_router(state: &AppState) -> Router {
    Router::new()
        .route("/t/public", get(whoami_public))
        .route("/t/secret", get(whoami_secret))
        .route("/t/account", get(whoami_account))
        .with_state(state.clone())
}

fn bearer_req(uri: &str, key: Option<&str>, site_header: Option<&str>) -> Request<Body> {
    let mut b = Request::builder().uri(uri);
    if let Some(k) = key {
        b = b.header(header::AUTHORIZATION, format!("Bearer {k}"));
    }
    if let Some(s) = site_header {
        b = b.header("x-tular-site", s);
    }
    b.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn key_extractors() {
    let h = harness().await;
    let db = &h.state.db;
    let (acc_a, site_a, _) = seed(db, Plan::Pro).await;
    let (_acc_b, site_b, _) = seed(db, Plan::Pro).await;
    let (_, pk) = auth::create_key(db, &acc_a.id, Some(&site_a.id), KeyKind::Pk, "pk")
        .await
        .unwrap();
    let (_, sk) = auth::create_key(db, &acc_a.id, Some(&site_a.id), KeyKind::Sk, "sk")
        .await
        .unwrap();
    let (ak_info, ak) = auth::create_key(db, &acc_a.id, None, KeyKind::Ak, "ak")
        .await
        .unwrap();
    let app = key_router(&h.state);

    // pk, sk resolve to their site; pk is allowed on public, 403 on secret
    let res = send(&app, bearer_req("/t/public", Some(&pk), None)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let v: serde_json::Value = serde_json::from_str(&text(res).await).unwrap();
    assert_eq!(v["site"], site_a.slug);
    assert_eq!(v["kind"], "pk");
    let res = send(&app, bearer_req("/t/public", Some(&sk), None)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = send(&app, bearer_req("/t/secret", Some(&pk), None)).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let res = send(&app, bearer_req("/t/secret", Some(&sk), None)).await;
    assert_eq!(res.status(), StatusCode::OK);

    // ak needs a site: header or query, own site only
    let res = send(&app, bearer_req("/t/secret", Some(&ak), None)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let v: serde_json::Value = serde_json::from_str(&text(res).await).unwrap();
    assert_eq!(v["error"]["code"], "site_required");
    let res = send(&app, bearer_req("/t/secret", Some(&ak), Some(&site_a.slug))).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = send(
        &app,
        bearer_req(&format!("/t/public?site={}", site_a.id), Some(&ak), None),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = send(&app, bearer_req("/t/secret", Some(&ak), Some(&site_b.slug))).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // account key endpoint: ak only
    let res = send(&app, bearer_req("/t/account", Some(&ak), None)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let res = send(&app, bearer_req("/t/account", Some(&sk), None)).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // missing, garbage, revoked: 401 JSON
    let res = send(&app, bearer_req("/t/public", None, None)).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = send(&app, bearer_req("/t/public", Some("tular_pk_nope"), None)).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    auth::revoke_key(db, &acc_a.id, &ak_info.id).await.unwrap();
    let res = send(&app, bearer_req("/t/secret", Some(&ak), Some(&site_a.slug))).await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(header_of(&res, "content-type").starts_with("application/json"));
}

#[tokio::test]
async fn security_headers_on_html() {
    let h = harness().await;
    let res = send(&h.app, get_req("/login")).await;
    assert!(header_of(&res, "content-type").starts_with("text/html"));
    assert!(header_of(&res, "content-security-policy").contains("default-src 'self'"));
    assert!(header_of(&res, "content-security-policy").contains("frame-ancestors 'none'"));
    assert_eq!(header_of(&res, "x-content-type-options"), "nosniff");
    assert_eq!(
        header_of(&res, "referrer-policy"),
        "strict-origin-when-cross-origin"
    );
    assert!(header_of(&res, "permissions-policy").contains("camera=()"));
    assert!(!res.headers().contains_key("strict-transport-security"));

    let mut cfg = test_config();
    cfg.base_url = "https://tular.example.com".into();
    let h = harness_with(cfg).await;
    let res = send(&h.app, get_req("/login")).await;
    assert_eq!(
        header_of(&res, "strict-transport-security"),
        "max-age=31536000"
    );
    // verify pages never leak the token through Referer
    let res = send(&h.app, get_req("/auth/verify?t=x")).await;
    assert_eq!(header_of(&res, "referrer-policy"), "no-referrer");
}

#[tokio::test]
async fn errors_are_json_on_api_and_html_elsewhere() {
    let h = harness().await;
    let res = send(&h.app, get_req("/v1/nothing")).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(header_of(&res, "content-type").starts_with("application/json"));
    let v: serde_json::Value = serde_json::from_str(&text(res).await).unwrap();
    assert_eq!(v["error"]["code"], "not_found");

    let res = send(&h.app, get_req("/nothing-here")).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(header_of(&res, "content-type").starts_with("text/html"));
    assert!(text(res).await.contains("Halaman tidak ketemu"));
}

#[tokio::test]
async fn static_assets_served() {
    let h = harness().await;
    let res = send(&h.app, get_req("/static/app.css")).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(header_of(&res, "content-type").starts_with("text/css"));
    let res = send(&h.app, get_req("/static/missing.css")).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn login_is_rate_limited() {
    let h = harness().await;
    for _ in 0..10 {
        let res = send(&h.app, form_post("/login", "email=a%40example.com", &[])).await;
        assert_eq!(res.status(), StatusCode::OK);
    }
    let res = send(&h.app, form_post("/login", "email=a%40example.com", &[])).await;
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(text(res).await.contains("Kebanyakan permintaan"));
}

#[tokio::test]
async fn oversized_body_rejected() {
    let h = harness().await;
    let big = "a".repeat(70 * 1024);
    let res = send(&h.app, form_post("/login", &format!("email={big}"), &[])).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn get_verify_does_not_consume_the_token() {
    let h = harness().await;
    send(
        &h.app,
        form_post("/login", "email=scan%40mail.test.id", &[]),
    )
    .await;
    let mails = h.mailer.take();
    let link = mails[0]
        .text
        .lines()
        .find(|l| l.contains("/auth/verify?t="))
        .unwrap()
        .trim()
        .to_string();
    let path = link.strip_prefix("http://localhost:8080").unwrap();
    // a scanner prefetches the link several times
    for _ in 0..3 {
        let res = send(&h.app, get_req(path)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            header_of(&res, "set-cookie").is_empty(),
            "GET must not create a session"
        );
        let body = text(res).await;
        assert!(body.contains("method=\"post\"") && body.contains("action=\"/auth/verify\""));
    }
    // the person still gets in
    let res = press_login_link(&h, &link).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(header_of(&res, "set-cookie").starts_with("tular_s="));
}

#[tokio::test]
async fn login_is_throttled_per_address() {
    let h = harness().await;
    for _ in 0..4 {
        let res = send(
            &h.app,
            form_post("/login", "email=Spam%40mail.test.id", &[]),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(text(res).await.contains("Cek email kamu"));
    }
    assert_eq!(
        h.mailer.take().len(),
        3,
        "3 per 15 minutes, 4th silently dropped"
    );
    // another address is unaffected
    send(
        &h.app,
        form_post("/login", "email=other%40mail.test.id", &[]),
    )
    .await;
    assert_eq!(h.mailer.take().len(), 1);
    // same through the API signup
    for _ in 0..4 {
        let res = send(
            &h.app,
            Request::builder()
                .method(Method::POST)
                .uri("/v1/signup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"email":"spam@mail.test.id"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::ACCEPTED);
    }
    assert!(h.mailer.take().is_empty(), "already throttled via /login");
}
