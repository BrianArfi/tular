//! The live demo shop at `/demo` (static files from `examples/demo-shop`, MIT).
//!
//! Without `TULAR_DEMO_SITE` it is the static page where visitors paste their own public key.
//! With it, the server substitutes the key and promo into the page and `POST /demo/checkout`
//! records a pretend purchase on the demo site, so the whole loop (slot counter, referral link,
//! commission, portal) works without any setup by the visitor.
//!
//! `/en/demo` and `/en/demo/thank-you` are the same demo with English page copy. The demo
//! site itself stays Indonesian, so the share card and the portal are Indonesian.

use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use axum::{
    Form, Router,
    extract::{Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use tular_core::{Actor, Error, SiteCtx, accounts, crypto::random_base62, products, sites};
use tular_promo::{CustomerInput, QuoteInput, QuoteItem, QuoteMode, pricing};
use tular_referral::{ConversionInput, ConversionSource, conversions};

const DEMO_INDEX: &str = include_str!("../../../../examples/demo-shop/index.html");
const DEMO_THANKS: &str = include_str!("../../../../examples/demo-shop/thank-you.html");
const DEMO_INDEX_EN: &str = include_str!("../../../../examples/demo-shop/en/index.html");
const DEMO_THANKS_EN: &str = include_str!("../../../../examples/demo-shop/en/thank-you.html");
const DEMO_CSS: &str = include_str!("../../../../examples/demo-shop/demo.css");
const DEMO_JS: &str = include_str!("../../../../examples/demo-shop/demo.js");

/// SKU of the demo product; the quote uses its server-side price when it exists.
const DEMO_SKU: &str = "kelas-ai";
const FALLBACK_SUBTOTAL: i64 = 499_000;
const PRODUCT_NAME: &str = "Kelas AI untuk Pemula";
const NAME_MAX: usize = 60;
const CACHE: &str = "public, max-age=300, must-revalidate";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/demo", get(index))
        .route("/demo/", get(index))
        .route("/demo/thank-you", get(thanks))
        .route("/demo/checkout", post(checkout))
        .route("/en/demo", get(index_en))
        .route("/en/demo/", get(index_en))
        .route("/en/demo/thank-you", get(thanks_en))
        .route(
            "/demo/demo.css",
            get(|| asset("text/css; charset=utf-8", DEMO_CSS)),
        )
        .route(
            "/demo/demo.js",
            get(|| asset("text/javascript; charset=utf-8", DEMO_JS)),
        )
}

async fn asset(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (header::CACHE_CONTROL, HeaderValue::from_static(CACHE)),
        ],
        body,
    )
        .into_response()
}

/// Placeholders look like `%%NAME%%`; unsubstituted ones are left for demo.js to detect.
fn fill(page: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = page.to_string();
    for (k, v) in pairs {
        out = out.replace(&format!("%%{k}%%"), v);
    }
    out
}

/// Only characters our own tokens and keys use, so the value is safe inside an attribute.
fn safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// `/a/<token>` and nothing else (no scheme, no host, no query).
fn safe_portal_path(s: &str) -> bool {
    s.strip_prefix("/a/").is_some_and(safe_token)
}

/// Demo key, promo id and live flag, only set when `TULAR_DEMO_SITE` is configured.
fn demo_env(st: &AppState) -> (Option<&str>, Option<&str>, bool) {
    let c = &st.cfg;
    let live = c.demo_site.is_some();
    let key = if live { c.demo_pk.as_deref() } else { None }.filter(|k| safe_token(k));
    let promo = if live { c.demo_promo.as_deref() } else { None }.filter(|k| safe_token(k));
    (key, promo, live)
}

async fn index(State(st): State<AppState>) -> Response {
    index_page(&st, DEMO_INDEX)
}

async fn index_en(State(st): State<AppState>) -> Response {
    index_page(&st, DEMO_INDEX_EN)
}

fn index_page(st: &AppState, src: &str) -> Response {
    let (key, promo, live) = demo_env(st);
    let page = fill(
        src,
        &[
            ("DEMO_KEY", key.unwrap_or("")),
            ("DEMO_PROMO", promo.unwrap_or("")),
            ("DEMO_CHECKOUT", if live { "1" } else { "" }),
        ],
    );
    let mut res = Html(page).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(CACHE));
    res
}

#[derive(Deserialize)]
struct ThanksQuery {
    t: Option<String>,
    p: Option<String>,
}

async fn thanks(State(st): State<AppState>, Query(q): Query<ThanksQuery>) -> Response {
    thanks_page(&st, DEMO_THANKS, q)
}

async fn thanks_en(State(st): State<AppState>, Query(q): Query<ThanksQuery>) -> Response {
    thanks_page(&st, DEMO_THANKS_EN, q)
}

fn thanks_page(st: &AppState, src: &str, q: ThanksQuery) -> Response {
    let (key, _promo, live) = demo_env(st);
    let token = q.t.as_deref().filter(|t| safe_token(t)).unwrap_or("");
    let portal = q.p.as_deref().filter(|p| safe_portal_path(p)).unwrap_or("");
    let page = fill(
        src,
        &[
            (
                "SHARE_ATTR",
                if token.is_empty() {
                    ""
                } else {
                    "data-tular-share"
                },
            ),
            ("SHARE_TOKEN", token),
            ("PORTAL_PATH", portal),
            ("DEMO_KEY", key.unwrap_or("")),
            ("DEMO_CHECKOUT", if live { "1" } else { "" }),
        ],
    );
    let mut res = Html(page).into_response();
    // depends on the query string: never cache
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

#[derive(Deserialize)]
struct CheckoutForm {
    name: String,
    code: Option<String>,
    r#ref: Option<String>,
    lang: Option<String>,
}

fn clean(s: Option<String>, max: usize) -> Option<String> {
    s.map(|v| v.trim().chars().take(max).collect::<String>())
        .filter(|v| !v.is_empty())
}

/// Pretend purchase on the demo site: reserve a quote (slot counter moves), then record the
/// conversion with a synthetic buyer so the referral chain and the buyer's own share card work.
async fn checkout(
    State(st): State<AppState>,
    Form(form): Form<CheckoutForm>,
) -> AppResult<Response> {
    let Some(slug) = st.cfg.demo_site.as_deref() else {
        return Err(Error::NotFound.into());
    };
    let en = form.lang.as_deref() == Some("en");
    let name = form.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "name_required",
            if en {
                "Please enter your name."
            } else {
                "Nama wajib diisi."
            },
        ));
    }
    if name.chars().count() > NAME_MAX {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            "name_too_long",
            if en {
                "The name can be 60 characters at most."
            } else {
                "Nama maksimal 60 karakter."
            },
        ));
    }
    let code = clean(form.code, 64);
    let ref_code = clean(form.r#ref, 64);

    let site = sites::by_slug(&st.db, slug).await?;
    let account = accounts::get(&st.db, &site.account_id).await?;
    let ctx = SiteCtx {
        site,
        account,
        actor: Actor::System,
        key_kind: None,
    };

    let tag = random_base62(12).to_lowercase();
    let order_id = format!("demo-{tag}");
    let email = format!("buyer-{tag}@demo.invalid");
    let customer = CustomerInput {
        email: Some(email),
        phone: None,
        name: Some(name),
    };

    let has_product = products::list(&st.db, &ctx)
        .await?
        .iter()
        .any(|p| p.active && p.sku == DEMO_SKU);
    let (items, subtotal) = if has_product {
        (
            Some(vec![QuoteItem {
                sku: Some(DEMO_SKU.into()),
                name: None,
                unit_price: None,
                qty: Some(1),
            }]),
            None,
        )
    } else {
        (None, Some(FALLBACK_SUBTOTAL))
    };
    let quote = pricing::quote(
        &st.db,
        &st.cfg,
        &ctx,
        QuoteInput {
            items,
            subtotal,
            code: code.clone(),
            r#ref: ref_code.clone(),
            customer: Some(customer.clone()),
            checkout_ref: Some(order_id.clone()),
            reserve: Some(true),
        },
        QuoteMode::Reserve,
    )
    .await?;

    let result = conversions::record(
        &st.db,
        &st.cfg,
        &st.secrets,
        &ctx,
        ConversionInput {
            order_id,
            quote_id: quote.quote_id.clone(),
            amount_paid: quote.total,
            currency: None,
            customer: Some(customer),
            code,
            r#ref: ref_code,
            product_name: Some(PRODUCT_NAME.into()),
            subtotal: Some(quote.subtotal),
            occurred_at: None,
            metadata: Some(serde_json::json!({"demo": true})),
        },
        ConversionSource::Api,
    )
    .await?;

    let mut to = String::from(if en {
        "/en/demo/thank-you"
    } else {
        "/demo/thank-you"
    });
    let mut sep = '?';
    if let Some(t) = &result.share_token {
        to.push_str(&format!("{sep}t={}", enc(t)));
        sep = '&';
    }
    if let Some(url) = &result.portal_url {
        let path = url
            .strip_prefix(st.cfg.base_url.as_str())
            .unwrap_or(url.as_str());
        if safe_portal_path(path) {
            to.push_str(&format!("{sep}p={}", enc(path)));
        }
    }
    Ok(Redirect::to(&to).into_response())
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
