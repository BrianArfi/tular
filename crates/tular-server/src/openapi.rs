//! OpenAPI document (`/openapi.json`) and the Scalar reference UI (`/docs/api`).
//!
//! The global CSP forbids inline scripts and styles, but the Scalar page is one self-contained
//! HTML file with inline script and style. Only the `/docs/api` route therefore sends its own,
//! relaxed `Content-Security-Policy` (`script-src` and `style-src` get `'unsafe-inline'`,
//! `img-src`/`font-src` get `data:`). The security middleware never overwrites a CSP a handler
//! already set, so every other HTML page keeps the strict policy. The page serves no user
//! content and holds no cookies, so the relaxation stays contained.
use crate::{
    api::{account, catalog, errors, public, referral, svc},
    app::AppState,
};
use axum::{
    Json, Router,
    http::{HeaderValue, header},
    response::{Html, IntoResponse},
    routing::get,
};
use utoipa::{
    Modify, OpenApi,
    openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme},
};

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(
                            "Tular API key: `tular_pk_...` (browser safe), `tular_sk_...` (secret, one site) or `tular_ak_...` (account). Account keys select a site with the `X-Tular-Site` header or `?site=`.",
                        ))
                        .build(),
                ),
            );
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Tular API",
        version = env!("CARGO_PKG_VERSION"),
        description = "Promo and referral engine. Money is an integer in minor units (IDR has no decimals, so 1 = Rp1). Percent values are basis points (1000 = 10%). Times are RFC 3339 strings. Errors look like `{\"error\":{\"code\":\"...\",\"message\":\"...\",\"field\":null}}`. Lists return `{\"data\":[...],\"next_cursor\":null}` and accept `limit` (default 50, max 200) and `cursor`.",
        license(name = "AGPL-3.0-only")
    ),
    paths(
        public::config, public::quote, public::slots, public::track_click, public::share_kit,
        public::signup,
        account::me, account::list_sites, account::create_site, account::update_site,
        account::list_keys, account::create_key, account::revoke_key,
        catalog::list_products, catalog::upsert_product, catalog::patch_product, catalog::delete_product,
        catalog::list_promos, catalog::create_promo, catalog::get_promo, catalog::update_promo, catalog::promo_stats,
        catalog::list_codes, catalog::create_codes, catalog::patch_code,
        referral::get_program, referral::put_program,
        referral::list_affiliates, referral::create_affiliate, referral::get_affiliate,
        referral::update_affiliate, referral::rotate_portal, referral::affiliate_referrals,
        referral::list_conversions, referral::record_conversion, referral::get_conversion,
        referral::refund_conversion, referral::list_commissions,
        referral::list_payouts, referral::mark_paid, referral::reject_payout,
        referral::list_templates, referral::put_template, referral::reset_template, referral::preview_template,
        referral::list_webhooks, referral::create_webhook, referral::delete_webhook,
        referral::stats, referral::delete_customer,
    ),
    components(schemas(
        errors::ErrorBody, errors::ErrorDetail,
        svc::ConfigResponse, svc::PublicSiteInfo, svc::PublicProgram, svc::ProductPatch,
        svc::Me, svc::NewKey, svc::CreatedKey,
        public::ClickBody, public::SignupBody, public::SignupAccepted,
        catalog::CodePatch,
        referral::PortalLink, referral::PayoutNote, referral::NewWebhook,
        tular_core::Account, tular_core::Site, tular_core::ApiKeyInfo, tular_core::Product,
        tular_core::Plan, tular_core::KeyKind,
        tular_core::sites::NewSite, tular_core::sites::SitePatch, tular_core::products::ProductInput,
        tular_core::limits::Limits, tular_core::limits::Usage,
        tular_core::Page<tular_core::Site>, tular_core::Page<tular_core::ApiKeyInfo>,
        tular_core::Page<tular_core::Product>, tular_core::Page<tular_promo::Promo>,
        tular_core::Page<tular_promo::Code>, tular_core::Page<tular_referral::Affiliate>,
        tular_core::Page<tular_referral::Referral>, tular_core::Page<tular_referral::Conversion>,
        tular_core::Page<tular_referral::Commission>, tular_core::Page<tular_referral::Payout>,
        tular_core::Page<tular_referral::Template>, tular_core::Page<tular_referral::Webhook>,
        tular_promo::Promo, tular_promo::NewPromo, tular_promo::PromoPatch, tular_promo::Slots,
        tular_promo::PromoStats, tular_promo::Code, tular_promo::NewCodes,
        tular_promo::PromoKind, tular_promo::DiscountType, tular_promo::PromoStatus,
        tular_promo::CodeKind, tular_promo::CodeStatus,
        tular_promo::QuoteItem, tular_promo::CustomerInput, tular_promo::QuoteInput,
        tular_promo::DiscountSource, tular_promo::AppliedDiscount, tular_promo::RejectReason,
        tular_promo::RejectedCode, tular_promo::QuoteLine, tular_promo::QuoteResult,
        tular_referral::Program, tular_referral::ProgramInput, tular_referral::ProgramStatus,
        tular_referral::RateType, tular_referral::Attribution, tular_referral::LinkMode,
        tular_referral::Affiliate, tular_referral::NewAffiliate, tular_referral::AffiliatePatch,
        tular_referral::CreatedAffiliate, tular_referral::AffiliateStats, tular_referral::AffiliateStatus,
        tular_referral::AffiliateSource, tular_referral::Referral, tular_referral::ShareKit,
        tular_referral::ConversionInput, tular_referral::CustomerPublic, tular_referral::Conversion,
        tular_referral::ConversionResult, tular_referral::ConversionStatus, tular_referral::ConversionSource,
        tular_referral::Commission, tular_referral::CommissionStatus, tular_referral::CommissionKind,
        tular_referral::PayoutDetails, tular_referral::Payout, tular_referral::PayoutStatus,
        tular_referral::Template, tular_referral::TemplateInput, tular_referral::TemplateKind,
        tular_referral::Rendered, tular_referral::Webhook, tular_referral::CreatedWebhook,
        tular_referral::Overview, tular_referral::TopAffiliate, tular_referral::PromoUsage,
        tular_referral::DailyPoint,
    )),
    modifiers(&SecurityAddon),
    tags(
        (name = "browser", description = "Endpoints the widget calls from a visitor's browser (pk key, CORS)."),
        (name = "account", description = "Account, sites and keys (ak key)."),
        (name = "products"), (name = "promos"), (name = "codes"), (name = "program"),
        (name = "affiliates"), (name = "conversions"), (name = "commissions"), (name = "payouts"),
        (name = "templates"), (name = "webhooks"), (name = "stats"), (name = "customers"),
    )
)]
pub struct ApiDoc;

/// The assembled OpenAPI document.
pub fn document() -> utoipa::openapi::OpenApi {
    ApiDoc::openapi()
}

async fn openapi_json() -> impl IntoResponse {
    Json(document())
}

/// Relaxed CSP for the Scalar page only (see the module docs).
const SCALAR_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

async fn docs_page() -> impl IntoResponse {
    let html =
        utoipa_scalar::Scalar::new(serde_json::to_value(document()).unwrap_or_default()).to_html();
    (
        [(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(SCALAR_CSP),
        )],
        Html(html),
    )
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/openapi.json", get(openapi_json))
        .route("/docs/api", get(docs_page))
}
