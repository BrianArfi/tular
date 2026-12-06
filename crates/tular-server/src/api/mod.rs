//! REST API (contract section 7). Handlers are thin: extractor, service call, JSON.
use crate::app::AppState;
use axum::{
    Router, middleware,
    routing::{get, patch, post},
};

pub mod account;
pub mod catalog;
pub mod common;
pub mod errors;
pub mod extract;
pub mod public;
pub mod referral;
pub mod svc;

pub fn routes() -> Router<AppState> {
    // Browser endpoints: CORS layer, origin check in the `PkSite` extractor.
    let browser = Router::new()
        .route("/v1/config", get(public::config))
        .route("/v1/quote", post(public::quote))
        .route("/v1/promos/{id}/slots", get(public::slots))
        .route("/v1/track/click", post(public::track_click))
        .route("/v1/share-kit", get(public::share_kit))
        .route_layer(middleware::from_fn(common::pk_cors));

    // Everything below needs a secret or account key and sends no CORS headers.
    let secret = Router::new()
        .route(
            "/v1/products",
            get(catalog::list_products).post(catalog::upsert_product),
        )
        .route(
            "/v1/products/{id}",
            patch(catalog::patch_product).delete(catalog::delete_product),
        )
        .route(
            "/v1/promos",
            get(catalog::list_promos).post(catalog::create_promo),
        )
        .route(
            "/v1/promos/{id}",
            get(catalog::get_promo).patch(catalog::update_promo),
        )
        .route("/v1/promos/{id}/stats", get(catalog::promo_stats))
        .route(
            "/v1/codes",
            get(catalog::list_codes).post(catalog::create_codes),
        )
        .route("/v1/codes/{id}", patch(catalog::patch_code))
        .route(
            "/v1/program",
            get(referral::get_program).put(referral::put_program),
        )
        .route(
            "/v1/affiliates",
            get(referral::list_affiliates).post(referral::create_affiliate),
        )
        .route(
            "/v1/affiliates/{id}",
            get(referral::get_affiliate).patch(referral::update_affiliate),
        )
        .route(
            "/v1/affiliates/{id}/rotate-portal-link",
            post(referral::rotate_portal),
        )
        .route(
            "/v1/affiliates/{id}/referrals",
            get(referral::affiliate_referrals),
        )
        .route(
            "/v1/conversions",
            get(referral::list_conversions).post(referral::record_conversion),
        )
        .route("/v1/conversions/{id}", get(referral::get_conversion))
        .route(
            "/v1/conversions/{id}/refund",
            post(referral::refund_conversion),
        )
        .route("/v1/commissions", get(referral::list_commissions))
        .route("/v1/payouts", get(referral::list_payouts))
        .route("/v1/payouts/{id}/mark-paid", post(referral::mark_paid))
        .route("/v1/payouts/{id}/reject", post(referral::reject_payout))
        .route("/v1/templates", get(referral::list_templates))
        .route(
            "/v1/templates/{kind}",
            axum::routing::put(referral::put_template).delete(referral::reset_template),
        )
        .route(
            "/v1/templates/{kind}/preview",
            post(referral::preview_template),
        )
        .route(
            "/v1/webhooks",
            get(referral::list_webhooks).post(referral::create_webhook),
        )
        .route(
            "/v1/webhooks/{id}",
            axum::routing::delete(referral::delete_webhook),
        )
        .route("/v1/stats", get(referral::stats))
        .route(
            "/v1/customers/{id}",
            axum::routing::delete(referral::delete_customer),
        )
        .route("/v1/me", get(account::me))
        .route(
            "/v1/sites",
            get(account::list_sites).post(account::create_site),
        )
        .route("/v1/sites/{id}", patch(account::update_site))
        .route(
            "/v1/sites/{id}/keys",
            get(account::list_keys).post(account::create_key),
        )
        .route("/v1/keys/{id}", axum::routing::delete(account::revoke_key));

    Router::new()
        .merge(browser)
        .merge(secret)
        .route("/v1/signup", post(public::signup))
        .merge(crate::openapi::routes())
}
