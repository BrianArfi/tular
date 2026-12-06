//! Public pages: landing, docs, legal, llms files, widget script and the demo shop.
use crate::{app::AppState, error::AppResult, web::render};
use askama::Template;
use axum::{
    Router,
    extract::State,
    http::{HeaderValue, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use pulldown_cmark::{Options, Parser, html};
use std::sync::OnceLock;

const INTEGRASI_MD: &str = include_str!("../../../../docs/integrasi.md");
const MCP_MD: &str = include_str!("../../../../docs/MCP.md");
const LLMS_TXT: &str = include_str!("../../content/llms.txt");
/// Same text as the MCP resource `tular://docs/integration`.
pub const LLMS_FULL_TXT: &str = include_str!("../../content/llms-full.txt");
const WIDGET_JS: &str = include_str!("../../../../widget/w.js");
const DEMO_INDEX: &str = include_str!("../../../../examples/demo-shop/index.html");
const DEMO_THANKS: &str = include_str!("../../../../examples/demo-shop/thank-you.html");
const DEMO_CSS: &str = include_str!("../../../../examples/demo-shop/demo.css");
const DEMO_JS: &str = include_str!("../../../../examples/demo-shop/demo.js");

const PAGE_CACHE: &str = "public, max-age=300, must-revalidate";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(landing))
        .route("/docs", get(docs_integrasi))
        .route("/docs/mcp", get(docs_mcp))
        .route("/privacy", get(privacy))
        .route("/terms", get(terms))
        .route("/llms.txt", get(llms))
        .route("/llms-full.txt", get(llms_full))
        .route("/w.js", get(widget))
        .route("/demo", get(demo_index))
        .route("/demo/", get(demo_index))
        .route("/demo/thank-you", get(demo_thanks))
        .route("/demo/demo.css", get(demo_css))
        .route("/demo/demo.js", get(demo_js))
}

#[derive(Template)]
#[template(path = "public/landing.html")]
struct Landing {
    csrf: Option<String>,
}

#[derive(Template)]
#[template(path = "public/privacy.html")]
struct Privacy {
    csrf: Option<String>,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/terms.html")]
struct Terms {
    csrf: Option<String>,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/doc.html")]
struct Doc {
    csrf: Option<String>,
    title: &'static str,
    description: &'static str,
    active: &'static str,
    body: &'static str,
}

fn cached(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(PAGE_CACHE));
    res
}

async fn landing() -> AppResult<Response> {
    Ok(cached(render(Landing { csrf: None })?.into_response()))
}

async fn privacy(State(st): State<AppState>) -> AppResult<Response> {
    let page = Privacy {
        csrf: None,
        contact: st.cfg.contact.clone(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn terms(State(st): State<AppState>) -> AppResult<Response> {
    let page = Terms {
        csrf: None,
        contact: st.cfg.contact.clone(),
    };
    Ok(cached(render(page)?.into_response()))
}

fn markdown_to_html(md: &str) -> String {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut out = String::with_capacity(md.len() * 2);
    html::push_html(&mut out, Parser::new_ext(md, opts));
    out
}

fn integrasi_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| markdown_to_html(INTEGRASI_MD))
}

fn mcp_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| markdown_to_html(MCP_MD))
}

async fn docs_integrasi() -> AppResult<Response> {
    let page = Doc {
        csrf: None,
        title: "Panduan integrasi",
        description: "Pasang promo X orang pertama, kode promo, dan referral 2 lapis di website lo, langkah demi langkah.",
        active: "integrasi",
        body: integrasi_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn docs_mcp() -> AppResult<Response> {
    let page = Doc {
        csrf: None,
        title: "Panduan MCP",
        description: "Sambungkan Claude Code, Cursor, atau VS Code ke Tular lewat MCP.",
        active: "mcp",
        body: mcp_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

fn text(body: &'static str) -> Response {
    cached(
        (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            )],
            body,
        )
            .into_response(),
    )
}

async fn llms() -> Response {
    text(LLMS_TXT)
}

async fn llms_full() -> Response {
    text(LLMS_FULL_TXT)
}

async fn widget() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/javascript; charset=utf-8"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            ),
            (
                header::ACCESS_CONTROL_ALLOW_ORIGIN,
                HeaderValue::from_static("*"),
            ),
        ],
        WIDGET_JS,
    )
        .into_response()
}

async fn demo_index() -> Response {
    cached(Html(DEMO_INDEX).into_response())
}

async fn demo_thanks() -> Response {
    cached(Html(DEMO_THANKS).into_response())
}

async fn demo_css() -> Response {
    cached(
        (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/css; charset=utf-8"),
            )],
            DEMO_CSS,
        )
            .into_response(),
    )
}

async fn demo_js() -> Response {
    cached(
        (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/javascript; charset=utf-8"),
            )],
            DEMO_JS,
        )
            .into_response(),
    )
}
