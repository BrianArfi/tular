//! Bilingual landing, English docs and legal pages, hreflang, and static Range support.
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode, header},
};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{
    mail::MemoryMailer,
    testing::{test_config, test_db},
};
use tular_server::{AppState, router};

async fn app() -> (Router, tempfile::TempDir) {
    let (db, dir) = test_db().await;
    let mut cfg = test_config();
    cfg.contact = "halo@example.com".into();
    cfg.upgrade_wa = "628123456789".into();
    let secrets = Arc::new(cfg.secrets().unwrap());
    let state = AppState::new(db, Arc::new(cfg), secrets, Arc::new(MemoryMailer::new())).unwrap();
    (router::build(state), dir)
}

async fn get_h(app: &Router, uri: &str, range: Option<&str>) -> (Response<Body>, Vec<u8>) {
    let mut req = Request::builder().uri(uri);
    if let Some(r) = range {
        req = req.header(header::RANGE, r);
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = res.into_parts();
    let bytes = to_bytes(body, usize::MAX).await.unwrap().to_vec();
    (Response::from_parts(parts, Body::empty()), bytes)
}

async fn get(app: &Router, uri: &str) -> (Response<Body>, String) {
    let (res, b) = get_h(app, uri, None).await;
    (res, String::from_utf8(b).unwrap())
}

fn no_dashes(html: &str, what: &str) {
    assert!(
        !html.contains('\u{2014}') && !html.contains('\u{2013}'),
        "{what} has an em or en dash"
    );
}

#[tokio::test]
async fn english_pages_render() {
    let (app, _d) = app().await;
    for path in [
        "/en",
        "/en/",
        "/en/docs",
        "/en/docs/mcp",
        "/en/privacy",
        "/en/terms",
    ] {
        let (res, html) = get(&app, path).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(html.contains("<html lang=\"en\">"), "{path}");
        assert!(!html.contains("<script>"), "{path} inline script");
        assert!(!html.contains(" style=\""), "{path} inline style");
        no_dashes(&html, path);
    }
    let (_, html) = get(&app, "/en").await;
    assert!(html.contains("US$5") && html.contains("US$15"));
    assert!(html.contains("Own SMTP: unlimited"));
    assert!(html.contains("docker run -d --name tular"));
    assert!(html.contains("data-sim"));
    assert!(html.contains("mailto:") || html.contains("https://wa.me/628123456789"));
    let (_, docs) = get(&app, "/en/docs").await;
    assert!(docs.contains("<h1>Tular integration guide</h1>"));
    let (_, mcp) = get(&app, "/en/docs/mcp").await;
    assert!(mcp.contains("record_conversion"));
    let (_, terms) = get(&app, "/en/terms").await;
    assert!(terms.contains("AGPL-3.0") && terms.contains("2 levels"));
    let (_, privacy) = get(&app, "/en/privacy").await;
    assert!(privacy.contains("halo@example.com") && privacy.contains("UU PDP"));
}

#[tokio::test]
async fn indonesian_landing_has_new_pricing_and_wa_upgrade() {
    let (app, _d) = app().await;
    let (res, html) = get(&app, "/").await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(html.contains("<html lang=\"id\">"));
    for s in [
        "Rp19.000",
        "Rp49.000",
        "SMTP sendiri: tanpa batas",
        "data-sim",
    ] {
        assert!(html.contains(s), "missing {s}");
    }
    assert!(html.contains("https://wa.me/628123456789?text="));
    assert!(!html.contains("Rp99rb") && !html.contains("Rp299rb"));
    no_dashes(&html, "/");
}

#[tokio::test]
async fn hreflang_and_language_switcher() {
    let (app, _d) = app().await;
    for (path, id, en) in [
        ("/", "/", "/en"),
        ("/en", "/", "/en"),
        ("/docs", "/docs", "/en/docs"),
        ("/en/docs/mcp", "/docs/mcp", "/en/docs/mcp"),
        ("/privacy", "/privacy", "/en/privacy"),
        ("/en/terms", "/terms", "/en/terms"),
    ] {
        let (_, html) = get(&app, path).await;
        let base = "http://localhost:8080";
        assert!(
            html.contains(&format!("hreflang=\"id\" href=\"{base}{id}\"")),
            "{path} id"
        );
        assert!(
            html.contains(&format!("hreflang=\"en\" href=\"{base}{en}\"")),
            "{path} en"
        );
        assert!(html.contains("hreflang=\"x-default\""), "{path}");
        assert!(html.contains("class=\"lp-lang\""), "{path} switcher");
    }
}

#[tokio::test]
async fn no_accept_language_redirect() {
    let (app, _d) = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn static_files_support_range_requests() {
    let (app, _d) = app().await;
    let path = "/static/fonts/plus-jakarta-sans-latin-400.woff2";
    let (full, body) = get_h(&app, path, None).await;
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers()[header::ACCEPT_RANGES], "bytes");
    let len = body.len();

    let (part, bytes) = get_h(&app, path, Some("bytes=0-9")).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(bytes, body[..10]);
    assert_eq!(
        part.headers()[header::CONTENT_RANGE].to_str().unwrap(),
        format!("bytes 0-9/{len}")
    );
    assert_eq!(part.headers()[header::ACCEPT_RANGES], "bytes");

    let (tail, bytes) = get_h(&app, path, Some("bytes=-5")).await;
    assert_eq!(tail.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(bytes, body[len - 5..]);

    let (bad, _) = get_h(&app, path, Some(&format!("bytes={len}-"))).await;
    assert_eq!(bad.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        bad.headers()[header::CONTENT_RANGE].to_str().unwrap(),
        format!("bytes */{len}")
    );
}

#[tokio::test]
async fn hero_video_is_served_as_mp4_with_range_when_present() {
    let (app, _d) = app().await;
    for lang in ["id", "en"] {
        let path = format!("/static/video/tular-hero-{lang}.mp4");
        let (res, body) = get_h(&app, &path, None).await;
        if res.status() == StatusCode::NOT_FOUND {
            continue; // the video builder has not produced this file yet
        }
        assert_eq!(res.headers()[header::CONTENT_TYPE], "video/mp4", "{path}");
        let (part, bytes) = get_h(&app, &path, Some("bytes=0-99")).await;
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT, "{path}");
        assert_eq!(bytes, body[..100.min(body.len())]);
        // the landing page only renders the video slot when both files exist
        let (_, html) = get(&app, if lang == "id" { "/" } else { "/en" }).await;
        assert!(html.contains("data-hero-video"), "{lang}");
    }
}

#[tokio::test]
async fn landing_is_agent_first_in_both_languages() {
    let (app, _d) = app().await;
    for (path, h1, title, cta, faq, blog, canonical) in [
        (
            "/",
            "Promo dan referral yang <em>disetel AI agent lo.</em>",
            "Tular: promo dan referral yang disetel AI agent lo",
            "Sambungin agent lo",
            "Gak pakai AI, bisa?",
            "href=\"/blog\"",
            "rel=\"canonical\" href=\"http://localhost:8080/\"",
        ),
        (
            "/en",
            "The promo and referral engine your <em>AI agent runs.</em>",
            "Tular: the promo and referral engine your AI agent runs",
            "Connect your agent",
            "No AI agent, can I still use it?",
            "href=\"/en/blog\"",
            "rel=\"canonical\" href=\"http://localhost:8080/en\"",
        ),
    ] {
        let (res, html) = get(&app, path).await;
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(html.contains(h1), "{path} h1");
        assert!(
            html.contains(&format!("<title>{title}</title>")),
            "{path} title"
        );
        assert!(
            html.contains(&format!("property=\"og:title\" content=\"{title}\"")),
            "{path} og:title"
        );
        assert!(
            html.contains("property=\"og:description\""),
            "{path} og:desc"
        );
        assert!(
            html.contains("MCP") && html.contains("Claude Code"),
            "{path}"
        );
        assert!(html.contains(canonical), "{path} canonical");
        assert!(html.contains("hreflang=\"x-default\""), "{path}");
        // hero CTA scrolls to the connect section, which exists
        assert!(html.contains("href=\"#connect\"") && html.contains("id=\"connect\""));
        assert!(html.contains(cta), "{path} cta");
        // hero chat + why-agent-first + prompts + nav anchors
        assert!(
            html.contains("lp-chat") && html.contains("data-typed"),
            "{path}"
        );
        assert!(html.contains("id=\"agent\"") && html.contains("href=\"/llms.txt\""));
        assert!(html.contains("tular-integrate"), "{path} skill");
        assert_eq!(
            html.matches("data-copy-target=\"prompt-").count(),
            6,
            "{path}"
        );
        assert!(html.contains(faq), "{path} faq");
        assert!(html.contains(blog), "{path} blog link");
        // the agent section comes before the simulator
        assert!(
            html.find("id=\"agent\"") < html.find("id=\"simulator\""),
            "{path}"
        );
        no_dashes(&html, path);
    }
}

#[tokio::test]
async fn dark_section_chips_have_readable_text() {
    let (app, _d) = app().await;
    // the chip that sits on the dark connect section carries the .lp-code class ...
    let (_, html) = get(&app, "/").await;
    let connect = &html[html.find("id=\"connect\"").unwrap()..];
    assert!(connect.contains("class=\"lp-code\""));
    // ... and the stylesheet gives it a dark-section variant with light text
    let (_, css) = get(&app, "/static/landing.css").await;
    assert!(css.contains(".lp-dark .lp-code { color: #e8fff1;"));
    assert!(css.contains(".lp-dark a:not(.btn)"));
}

#[tokio::test]
async fn llms_files_open_with_the_agent_first_connect_steps() {
    let (app, _d) = app().await;
    for path in ["/llms.txt", "/llms-full.txt"] {
        let (_, txt) = get(&app, path).await;
        assert!(txt.contains("Tular is agent-first"), "{path}");
        assert!(txt.contains("https://tular.brianarfi.com/mcp"), "{path}");
        assert!(txt.contains("tular_ak_"), "{path}");
    }
}

#[tokio::test]
async fn landing_connect_tabs_mirror_the_panel_agent_page() {
    let (app, _d) = app().await;
    for (path, tabs) in [
        ("/", ["AI apa aja", "Link connector", "Editor kode"]),
        ("/en", ["Any AI", "Connector link", "Code editor"]),
    ] {
        let (_, html) = get(&app, path).await;
        let mut at = 0;
        for label in tabs {
            let pos = html[at..]
                .find(&format!(">{label}</button>"))
                .unwrap_or_else(|| panic!("{path}: tab {label} missing or out of order"));
            at += pos;
        }
        // tab 1 shows a sample prompt with the placeholder key, tab 3 stacks the three editor snippets
        assert!(html.contains("id=\"snip-prompt\"") && html.contains("Bearer tular_ak_..."));
        for id in ["snip-link", "snip-cc", "snip-cursor", "snip-vscode"] {
            assert_eq!(
                html.matches(&format!("id=\"{id}\"")).count(),
                1,
                "{path} {id}"
            );
        }
        // no vendor-specific menu paths for ChatGPT any more
        assert!(!html.contains("Developer mode"), "{path}");
    }
}

#[tokio::test]
async fn landing_has_share_tags_and_a_video_that_waits() {
    let (app, _d) = app().await;
    for (path, lang) in [("/", "id"), ("/en", "en")] {
        let (_, html) = get(&app, path).await;
        let img = format!("http://localhost:8080/static/img/landing/panel-overview-{lang}.webp");
        assert!(
            html.contains(&format!("property=\"og:image\" content=\"{img}\"")),
            "{path} og:image"
        );
        assert!(html.contains("name=\"twitter:card\""), "{path} twitter");
        assert!(html.contains("application/ld+json"), "{path} json-ld");
        let desc = html
            .split("name=\"description\" content=\"")
            .nth(1)
            .unwrap();
        let desc = &desc[..desc.find('"').unwrap()];
        assert!(desc.chars().count() <= 155, "{path} description too long");
        assert!(!html.contains(" autoplay"), "{path} autoplay");
        assert!(
            html.contains(&format!("data-src=\"/static/video/tular-hero-{lang}.mp4\"")),
            "{path} deferred source"
        );
    }
}
