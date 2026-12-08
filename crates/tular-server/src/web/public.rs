//! Public pages in Indonesian (`/`) and English (`/en`): landing, docs, legal, llms files, widget.
//! No Accept-Language redirect: every URL is stable and each page links its twin with hreflang.
use crate::{app::AppState, error::AppResult, web::render};
use askama::Template;
use axum::{
    Router,
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
    routing::get,
};
use pulldown_cmark::{Options, Parser, html};
use std::sync::OnceLock;

const INTEGRASI_MD: &str = include_str!("../../../../docs/integrasi.md");
const INTEGRATION_EN_MD: &str = include_str!("../../../../docs/integration.md");
const MCP_MD: &str = include_str!("../../../../docs/MCP.md");
const MCP_EN_MD: &str = include_str!("../../../../docs/MCP.en.md");
const LLMS_TXT: &str = include_str!("../../content/llms.txt");
/// Same text as the MCP resource `tular://docs/integration`.
pub const LLMS_FULL_TXT: &str = include_str!("../../content/llms-full.txt");
const WIDGET_JS: &str = include_str!("../../../../widget/w.js");

const PAGE_CACHE: &str = "public, max-age=300, must-revalidate";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(landing_id))
        .route("/en", get(landing_en))
        .route("/en/", get(landing_en))
        .route("/docs", get(docs_integrasi))
        .route("/docs/mcp", get(docs_mcp))
        .route("/en/docs", get(docs_integration_en))
        .route("/en/docs/mcp", get(docs_mcp_en))
        .route("/privacy", get(privacy))
        .route("/terms", get(terms))
        .route("/en/privacy", get(privacy_en))
        .route("/en/terms", get(terms_en))
        .route("/llms.txt", get(llms))
        .route("/llms-full.txt", get(llms_full))
        .route("/w.js", get(widget))
}

/// What every public template needs to render the shared layout.
#[derive(Clone)]
struct Meta {
    lang: &'static str,
    /// Site-relative path of the Indonesian and English twin of this page.
    path_id: &'static str,
    path_en: &'static str,
    base_url: String,
}

impl Meta {
    fn new(
        st: &AppState,
        lang: &'static str,
        path_id: &'static str,
        path_en: &'static str,
    ) -> Self {
        Meta {
            lang,
            path_id,
            path_en,
            base_url: st.cfg.base_url.trim_end_matches('/').to_string(),
        }
    }
}

#[derive(Template)]
#[template(path = "public/landing_id.html")]
struct LandingId {
    m: Meta,
    has_video: bool,
    demo_pk: String,
    demo_promo: String,
    pro_href: String,
    biz_href: String,
}

#[derive(Template)]
#[template(path = "public/landing_en.html")]
struct LandingEn {
    m: Meta,
    has_video: bool,
    demo_pk: String,
    demo_promo: String,
    pro_href: String,
    biz_href: String,
}

#[derive(Template)]
#[template(path = "public/privacy.html")]
struct Privacy {
    m: Meta,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/terms.html")]
struct Terms {
    m: Meta,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/privacy_en.html")]
struct PrivacyEn {
    m: Meta,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/terms_en.html")]
struct TermsEn {
    m: Meta,
    contact: String,
}

#[derive(Template)]
#[template(path = "public/doc.html")]
struct Doc {
    m: Meta,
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

/// Only characters our own tokens and keys use, so the value is safe inside an attribute.
fn safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Demo key and promo, only when the live demo is configured and the values are attribute-safe.
fn demo(st: &AppState) -> (String, String) {
    let c = &st.cfg;
    if c.demo_site.is_none() {
        return (String::new(), String::new());
    }
    match (c.demo_pk.as_deref(), c.demo_promo.as_deref()) {
        (Some(k), Some(p)) if safe_token(k) && safe_token(p) => (k.to_string(), p.to_string()),
        _ => (String::new(), String::new()),
    }
}

/// The hero video slot is only rendered when both the mp4 and its poster are embedded.
fn hero_video(lang: &str) -> bool {
    crate::assets::exists(&format!("video/tular-hero-{lang}.mp4"))
        && crate::assets::exists(&format!("video/tular-hero-{lang}-poster.webp"))
}

fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn upgrade_email() -> String {
    std::env::var("TULAR_UPGRADE_EMAIL")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "@.+-_".contains(*c))
        .collect()
}

/// Upgrade link for a paid plan. ID pages: WhatsApp with a prefilled message. EN pages: mailto,
/// falling back to WhatsApp, then to the login page when nothing is configured.
fn upgrade_href(st: &AppState, lang: &str, plan: &str, price: &str) -> String {
    let wa = st.cfg.upgrade_wa.trim();
    let wa_ok = !wa.is_empty() && wa.chars().all(|c| c.is_ascii_digit());
    if lang == "en" {
        let mail = upgrade_email();
        let subject = format!("Upgrade to Tular {plan}");
        let body = format!(
            "Hi, I would like to upgrade to the {plan} plan ({price}/month). My account email: "
        );
        if !mail.is_empty() {
            return format!(
                "mailto:{mail}?subject={}&body={}",
                pct(&subject),
                pct(&body)
            );
        }
        if wa_ok {
            return format!("https://wa.me/{wa}?text={}", pct(&body));
        }
        return "/login".to_string();
    }
    if wa_ok {
        let text =
            format!("Halo, gw mau upgrade Tular ke paket {plan} ({price}/bulan). Email akun gw: ");
        return format!("https://wa.me/{wa}?text={}", pct(&text));
    }
    "/login".to_string()
}

async fn landing_id(State(st): State<AppState>) -> AppResult<Response> {
    let (demo_pk, demo_promo) = demo(&st);
    let page = LandingId {
        m: Meta::new(&st, "id", "/", "/en"),
        has_video: hero_video("id"),
        demo_pk,
        demo_promo,
        pro_href: upgrade_href(&st, "id", "Pro", "Rp19.000"),
        biz_href: upgrade_href(&st, "id", "Bisnis", "Rp49.000"),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn landing_en(State(st): State<AppState>) -> AppResult<Response> {
    let (demo_pk, demo_promo) = demo(&st);
    let page = LandingEn {
        m: Meta::new(&st, "en", "/", "/en"),
        has_video: hero_video("en"),
        demo_pk,
        demo_promo,
        pro_href: upgrade_href(&st, "en", "Pro", "US$5"),
        biz_href: upgrade_href(&st, "en", "Business", "US$15"),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn privacy(State(st): State<AppState>) -> AppResult<Response> {
    let page = Privacy {
        m: Meta::new(&st, "id", "/privacy", "/en/privacy"),
        contact: st.cfg.contact.clone(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn terms(State(st): State<AppState>) -> AppResult<Response> {
    let page = Terms {
        m: Meta::new(&st, "id", "/terms", "/en/terms"),
        contact: st.cfg.contact.clone(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn privacy_en(State(st): State<AppState>) -> AppResult<Response> {
    let page = PrivacyEn {
        m: Meta::new(&st, "en", "/privacy", "/en/privacy"),
        contact: st.cfg.contact.clone(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn terms_en(State(st): State<AppState>) -> AppResult<Response> {
    let page = TermsEn {
        m: Meta::new(&st, "en", "/terms", "/en/terms"),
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

fn integration_en_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| markdown_to_html(INTEGRATION_EN_MD))
}

fn mcp_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| markdown_to_html(MCP_MD))
}

fn mcp_en_html() -> &'static str {
    static HTML: OnceLock<String> = OnceLock::new();
    HTML.get_or_init(|| markdown_to_html(MCP_EN_MD))
}

async fn docs_integrasi(State(st): State<AppState>) -> AppResult<Response> {
    let page = Doc {
        m: Meta::new(&st, "id", "/docs", "/en/docs"),
        title: "Panduan integrasi",
        description: "Pasang promo X orang pertama, kode promo, dan referral 2 lapis di website lo, langkah demi langkah.",
        active: "integrasi",
        body: integrasi_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn docs_mcp(State(st): State<AppState>) -> AppResult<Response> {
    let page = Doc {
        m: Meta::new(&st, "id", "/docs/mcp", "/en/docs/mcp"),
        title: "Panduan MCP",
        description: "Sambungin AI apa aja ke Tular lewat MCP: link connector, prompt siap tempel, atau konfigurasi editor.",
        active: "mcp",
        body: mcp_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn docs_integration_en(State(st): State<AppState>) -> AppResult<Response> {
    let page = Doc {
        m: Meta::new(&st, "en", "/docs", "/en/docs"),
        title: "Integration guide",
        description: "Add first-N-buyers pricing, promo codes and 2-level referrals to your website, step by step.",
        active: "integrasi",
        body: integration_en_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn docs_mcp_en(State(st): State<AppState>) -> AppResult<Response> {
    let page = Doc {
        m: Meta::new(&st, "en", "/docs/mcp", "/en/docs/mcp"),
        title: "MCP guide",
        description: "Connect any AI to Tular through MCP: a connector link, a paste-in prompt, or an editor config.",
        active: "mcp",
        body: mcp_en_html(),
    };
    Ok(cached(render(page)?.into_response()))
}

async fn llms(State(st): State<AppState>) -> Response {
    owned_text(crate::blog::web::llms_with_blog(&st, LLMS_TXT).await)
}

async fn llms_full(State(st): State<AppState>) -> Response {
    owned_text(crate::blog::web::llms_with_blog(&st, LLMS_FULL_TXT).await)
}

fn owned_text(body: String) -> Response {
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
