//! The 32 MCP tools. Each calls the same service functions as the REST API (see `api::svc`),
//! with actor `mcp:<key id>`. Tool errors carry the REST error body as JSON text.
use super::McpCaller;
use crate::{
    api::{
        common::site_required,
        svc::{self, NewKey},
    },
    error::AppError,
};
use axum::http::StatusCode;
use rmcp::{
    handler::server::common::schema_for_type,
    model::{
        CallToolResult, ContentBlock, GetPromptResult, JsonObject, Prompt, PromptArgument,
        PromptMessage, Role, Tool, ToolAnnotations,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tular_core::{
    AccountCtx, Actor, Error, KeyKind, SiteCtx, products,
    products::ProductInput,
    sites,
    sites::{NewSite, SitePatch},
};
use tular_promo::{
    CodeKind, NewCodes, NewPromo, PromoPatch, PromoStatus, QuoteInput, codes, promos,
};
use tular_referral::{
    AffiliatePatch, AffiliateStatus, ConversionInput, ConversionSource, ConversionStatus,
    NewAffiliate, PayoutStatus, ProgramInput, TemplateInput, TemplateKind, conversions, program,
    templates, webhooks,
};

// ------------------------------------------------------------------ helpers

fn invalid_args(e: serde_json::Error) -> AppError {
    AppError::new(
        StatusCode::BAD_REQUEST,
        "invalid_arguments",
        &format!("invalid tool arguments: {e}"),
    )
}

fn parse_args<T: DeserializeOwned>(raw: Value) -> Result<T, AppError> {
    serde_json::from_value(raw).map_err(invalid_args)
}

fn to_json<T: Serialize>(v: &T) -> Result<Value, AppError> {
    serde_json::to_value(v).map_err(|e| Error::Internal(anyhow::Error::new(e)).into())
}

/// Account-level tools need an account key.
fn account_ctx(cx: &McpCaller) -> Result<AccountCtx, AppError> {
    if cx.key.kind != KeyKind::Ak {
        return Err(AppError::new(
            StatusCode::FORBIDDEN,
            "account_key_required",
            "this tool needs an account key (tular_ak_...)",
        ));
    }
    Ok(AccountCtx {
        account: cx.account.clone(),
        actor: Actor::Mcp(cx.key.id.clone()),
    })
}

/// Site context: `sk` keys are bound to their site (an explicit `site` must match it), `ak`
/// keys must name one.
async fn site_ctx(cx: &McpCaller, site: Option<&str>) -> Result<SiteCtx, AppError> {
    let st = &cx.state;
    let site = site.map(str::trim).filter(|s| !s.is_empty());
    let resolved = match cx.key.kind {
        KeyKind::Sk => {
            let bound = cx.key.site_id.as_deref().ok_or(Error::Forbidden)?;
            let own = sites::resolve(&st.db, &cx.account, bound).await?;
            if let Some(s) = site {
                let asked = sites::resolve(&st.db, &cx.account, s).await?;
                if asked.id != own.id {
                    return Err(Error::Forbidden.into());
                }
            }
            own
        }
        KeyKind::Ak => {
            let s = site.ok_or_else(site_required)?;
            sites::resolve(&st.db, &cx.account, s).await?
        }
        KeyKind::Pk => return Err(Error::Forbidden.into()),
    };
    Ok(SiteCtx {
        site: resolved,
        account: cx.account.clone(),
        actor: Actor::Mcp(cx.key.id.clone()),
        key_kind: Some(cx.key.kind),
    })
}

// ------------------------------------------------------------------ argument types

/// Site selector shared by most tools.
macro_rules! args {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $f:ident : $t:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Deserialize, JsonSchema)]
        struct $name {
            /// Site slug or id. Required with account keys (tular_ak_), optional with secret keys.
            site: Option<String>,
            $($(#[$fm])* $f: $t,)*
        }
    };
}

#[derive(Debug, Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListArgs {
    /// Page size, default 50, max 200.
    limit: Option<i64>,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateSiteArgs {
    #[serde(flatten)]
    input: NewSite,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UpdateSiteArgs {
    /// Site slug or id.
    site: String,
    #[serde(flatten)]
    patch: SitePatch,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateKeyArgs {
    /// Site slug or id.
    site: String,
    /// `pk` (public, safe in a browser) or `sk` (secret, server only).
    kind: KeyKind,
    /// Label shown in the dashboard.
    name: Option<String>,
}

args!(SiteArgs {});
args!(SiteListArgs {
    /// Page size, default 50, max 200.
    limit: Option<i64>,
    /// `next_cursor` from the previous page.
    cursor: Option<String>,
});
args!(UpsertProductArgs {
    /// Your product SKU (unique per site).
    sku: String,
    name: String,
    /// Unit price in minor units (IDR: rupiah, 199000 = Rp199.000).
    price: i64,
    /// Default true.
    active: Option<bool>,
});
args!(ListPromosArgs {
    status: Option<PromoStatus>,
    limit: Option<i64>,
    cursor: Option<String>,
});
args!(CreatePromoArgs {
    #[serde(flatten)]
    input: NewPromo,
});
args!(UpdatePromoArgs {
    /// Promo id (prm_...).
    id: String,
    #[serde(flatten)]
    patch: PromoPatch,
});
args!(IdArgs {
    /// Record id.
    id: String,
});
args!(CreateCodesArgs {
    #[serde(flatten)]
    input: NewCodes,
});
args!(ListCodesArgs {
    /// Only codes of this promo (prm_...).
    promo_id: Option<String>,
    kind: Option<CodeKind>,
    limit: Option<i64>,
    cursor: Option<String>,
});
args!(QuoteArgs {
    #[serde(flatten)]
    input: QuoteInput,
});
args!(UpdateProgramArgs {
    #[serde(flatten)]
    input: ProgramInput,
});
args!(ListAffiliatesArgs {
    status: Option<AffiliateStatus>,
    /// Search name, email, phone or code.
    q: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
});
args!(CreateAffiliateArgs {
    #[serde(flatten)]
    input: NewAffiliate,
});
args!(UpdateAffiliateArgs {
    /// Affiliate id (aff_...).
    id: String,
    #[serde(flatten)]
    patch: AffiliatePatch,
});
args!(RecordConversionArgs {
    #[serde(flatten)]
    input: ConversionInput,
});
args!(ListConversionsArgs {
    status: Option<ConversionStatus>,
    affiliate_id: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
});
args!(ListPayoutsArgs {
    status: Option<PayoutStatus>,
    limit: Option<i64>,
    cursor: Option<String>,
});
args!(PayoutDecisionArgs {
    /// Payout id (pay_...).
    id: String,
    /// Free text note, for example the transfer reference.
    note: Option<String>,
});
args!(UpdateTemplateArgs {
    kind: TemplateKind,
    #[serde(flatten)]
    input: TemplateInput,
});
args!(PreviewTemplateArgs {
    kind: TemplateKind,
    #[serde(flatten)]
    input: TemplateInput,
});
args!(StatsArgs {
    /// RFC 3339 or YYYY-MM-DD. Default: 30 days before `to`.
    from: Option<String>,
    /// RFC 3339 or YYYY-MM-DD (a bare date means end of that day). Default: now.
    to: Option<String>,
});
args!(CreateWebhookArgs {
    /// https URL that receives signed POSTs.
    url: String,
    /// Event names, default ["*"]. Known: conversion.created, conversion.refunded, affiliate.created, commission.approved, payout.paid, reminder.due.
    events: Option<Vec<String>>,
});

// ------------------------------------------------------------------ table

macro_rules! tools {
    ($( $name:literal, $ro:literal, $desc:literal, $ty:ty, |$cx:ident, $a:ident| $body:block )+) => {
        pub fn tool_defs() -> Vec<Tool> {
            vec![$(
                Tool::new($name, $desc, schema_for_type::<$ty>())
                    .with_annotations(ToolAnnotations::new().read_only($ro))
            ),+]
        }

        async fn dispatch(cx: &McpCaller, name: &str, raw: Value) -> Result<Value, AppError> {
            match name {
                $( $name => {
                    let $a: $ty = parse_args(raw)?;
                    let $cx = cx;
                    $body
                } )+
                other => Err(AppError::new(
                    StatusCode::NOT_FOUND,
                    "unknown_tool",
                    &format!("unknown tool {other}"),
                )),
            }
        }
    };
}

tools! {
    "whoami", true,
    "Show the account behind this key: effective plan, plan limits, usage this month, the sites this key can see and the key kind.",
    NoArgs, |cx, _a| {
        to_json(&svc::me(&cx.state, &cx.account, &cx.key).await?)
    }

    "list_sites", true,
    "List the sites of this account (secret keys see only their own site). Each site has slug, url, currency (IDR has exponent 0), timezone and allowed_origins.",
    ListArgs, |cx, a| {
        let all = sites::list(&cx.state.db, &cx.account.id).await?;
        let all: Vec<_> = match (&cx.key.kind, &cx.key.site_id) {
            (KeyKind::Sk, Some(id)) => all.into_iter().filter(|s| &s.id == id).collect(),
            _ => all,
        };
        to_json(&svc::page_of_vec(all, a.limit, a.cursor.as_deref()))
    }

    "create_site", false,
    "Create a site (account key only). `name` and `url` are required; `slug` defaults to a slug of the name; `currency` defaults to IDR; `timezone` defaults to Asia/Jakarta. Fails with limit_exceeded when the plan has no room for another site.",
    CreateSiteArgs, |cx, a| {
        let actx = account_ctx(cx)?;
        to_json(&sites::create(&cx.state.db, &cx.state.cfg, &actx.account, a.input).await?)
    }

    "update_site", false,
    "Update a site (account key only): name, url, allowed_origins (list of https://host origins that may call browser endpoints, empty means any), branding (false needs a paid plan), timezone, locale (id or en, the language of the portal, emails, widget and share message). Responses show has_smtp (bool) only.",
    UpdateSiteArgs, |cx, a| {
        let actx = account_ctx(cx)?;
        let sctx = svc::site_for_account(&cx.state, &actx, &a.site).await?;
        to_json(&sites::update(&cx.state.db, &cx.state.cfg, &sctx, a.patch).await?)
    }

    "create_api_key", false,
    "Create a pk (public, browser safe, read-only quotes and clicks) or sk (secret, full site access) key for a site (account key only). The raw key is in the result once; it cannot be read again.",
    CreateKeyArgs, |cx, a| {
        let actx = account_ctx(cx)?;
        to_json(&svc::key_create(&cx.state, &actx, &a.site, NewKey { kind: a.kind, name: a.name }).await?)
    }

    "list_products", true,
    "List the site's products. Quotes use these prices (server-trusted) when an item carries a matching sku. Prices are integers in minor units (IDR: rupiah).",
    SiteListArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let all = products::list(&cx.state.db, &ctx).await?;
        to_json(&svc::page_of_vec(all, a.limit, a.cursor.as_deref()))
    }

    "upsert_product", false,
    "Create or update a product by sku. price is the unit price in minor units (IDR: rupiah, 199000 = Rp199.000).",
    UpsertProductArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let input = ProductInput { sku: a.sku, name: a.name, price: a.price, active: a.active };
        to_json(&products::upsert(&cx.state.db, &ctx, input).await?)
    }

    "list_promos", true,
    "List promos with live slot counters (slots_used, slots_held, slots_remaining). Optional status filter: active, paused, archived.",
    ListPromosArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::promos_list(&cx.state, &ctx, a.status, a.limit, a.cursor.as_deref()).await?)
    }

    "create_promo", false,
    "Create a promo. kind: auto (applies by itself) or code (needs a promo code, pass `code` to create one now). discount_type: percent (value in basis points, 1000 = 10%, optional max_discount cap), fixed (value in minor units off the order, once per order) or fixed_price (value is the target unit price, for example an early bird price). Optional: min_subtotal, starts_at / ends_at (RFC 3339), slots_total (limited quantity), per_customer_limit, product_skus (scope), stackable (default true), priority (lower first, default 100).",
    CreatePromoArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&promos::create(&cx.state.db, &cx.state.cfg, &ctx, a.input).await?)
    }

    "update_promo", false,
    "Update a promo by id. Any field of create_promo may change, plus status: active, paused or archived. Percent values are basis points, money is minor units, times are RFC 3339.",
    UpdatePromoArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&promos::update(&cx.state.db, &cx.state.cfg, &ctx, &a.id, a.patch).await?)
    }

    "promo_stats", true,
    "Usage of a promo: number of uses, total discount given and revenue (minor units), and its slots.",
    IdArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&promos::stats(&cx.state.db, &ctx, &a.id).await?)
    }

    "create_codes", false,
    "Create promo codes for a promo of kind code. Single: pass `code` (3 to 32 chars of A-Z 0-9 _ -, stored uppercase). Bulk: pass `count` (1 to 1000, paid plans) and optional `prefix`. max_uses limits redemptions per code.",
    CreateCodesArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let made = codes::create(&cx.state.db, &cx.state.cfg, &ctx, a.input).await?;
        to_json(&tular_core::Page::new(made, None))
    }

    "list_codes", true,
    "List codes (promo codes and affiliate codes). Filter by promo_id or kind (promo or affiliate).",
    ListCodesArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let limit = tular_core::page::clamp_limit(a.limit);
        to_json(&codes::list(&cx.state.db, &ctx, a.promo_id.as_deref(), a.kind, limit, a.cursor.as_deref()).await?)
    }

    "quote", false,
    "Price an order with every applicable discount. Give `items` ([{sku|name, unit_price, qty}]) or `subtotal` (minor units), optional `code`, `ref` (affiliate code), `customer` {email, phone, name}. reserve=true holds promo slots for `checkout_ref` for 15 minutes (use it right before you send the buyer to pay, then pass the returned quote_id to record_conversion). Without reserve nothing is written.",
    QuoteArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::quote(&cx.state, &ctx, a.input).await?)
    }

    "get_program", true,
    "Get the referral program: commission levels (l1, l2), buyer discount, hold_days, cookie_days, attribution, min_payout. Returns {\"program\": null} when none exists yet.",
    SiteArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let p = program::get(&cx.state.db, &ctx).await?;
        Ok(json!({"program": to_json(&p)?}))
    }

    "update_program", false,
    "Create or update the referral program. l1_value and l2_value: percent is basis points (2000 = 20%), fixed is minor units. Also buyer_discount_type/value/max (what the referred buyer saves), hold_days (days before a commission is approved), cookie_days, attribution (last_click or first_click), min_payout (minor units), auto_enroll_buyers, open_signup, signup_requires_approval, landing_url, link_mode (auto = links on the site's own domain, landing?ref=CODE, once the widget is seen on the landing page; direct = always the own domain, the site must read ?ref= itself if it has no widget; tular = always the /r/ redirect).",
    UpdateProgramArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&program::upsert(&cx.state.db, &ctx, a.input).await?)
    }

    "list_affiliates", true,
    "List affiliates with their code, link and stats (clicks, referrals, pending/approved/paid commission in minor units). Filter by status (pending, active, blocked) or search with q.",
    ListAffiliatesArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::affiliates_list(&cx.state, &ctx, a.status, a.q.as_deref(), a.limit, a.cursor.as_deref()).await?)
    }

    "create_affiliate", false,
    "Create an affiliate: name plus email and/or phone (unique per site). Optional custom `code`, `parent_code` (level 2 upline) and status. The result has the share link and a portal_url with a secret token, shown once.",
    CreateAffiliateArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::affiliate_create(&cx.state, &ctx, a.input).await?)
    }

    "update_affiliate", false,
    "Update an affiliate by id: name, status (pending, active, blocked) or per-affiliate commission value overrides (l1_value_override, l2_value_override, same units as the program).",
    UpdateAffiliateArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::affiliate_update(&cx.state, &ctx, &a.id, a.patch).await?)
    }

    "record_conversion", false,
    "Record a paid order. order_id makes it idempotent (a replay returns the stored order with created=false). amount_paid is what the buyer actually paid in minor units. Pass quote_id from a reserved quote to consume its promo slots, and code / ref for attribution. Commissions, buyer auto-enrollment and webhooks follow from the program.",
    RecordConversionArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::record_conversion(&cx.state, &ctx, a.input, ConversionSource::Mcp).await?)
    }

    "refund_conversion", false,
    "Refund a conversion by id: pending and approved commissions are reversed, paid ones get a negative adjustment, promo slots are released. A second refund is a conflict.",
    IdArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&conversions::refund(&cx.state.db, &ctx, &a.id).await?)
    }

    "list_conversions", true,
    "List conversions (orders), newest first. Filter by status (completed, refunded) or affiliate_id. Amounts are minor units.",
    ListConversionsArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let limit = tular_core::page::clamp_limit(a.limit);
        to_json(&conversions::list(&cx.state.db, &ctx, a.status, a.affiliate_id.as_deref(), limit, a.cursor.as_deref()).await?)
    }

    "list_payouts", true,
    "List payouts that affiliates requested, with their payout destination (bank or e-wallet). Filter by status: requested, paid, rejected. Amounts are minor units.",
    ListPayoutsArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::payouts_list(&cx.state, &ctx, a.status, a.limit, a.cursor.as_deref()).await?)
    }

    "mark_payout_paid", false,
    "Mark a requested payout as paid after you transferred the money outside Tular. Its commissions become paid and the affiliate is notified.",
    PayoutDecisionArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::payout_mark_paid(&cx.state, &ctx, &a.id, a.note.as_deref().unwrap_or("")).await?)
    }

    "reject_payout", false,
    "Reject a requested payout. Its commissions return to approved and can be requested again.",
    PayoutDecisionArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::payout_reject(&cx.state, &ctx, &a.id, a.note.as_deref().unwrap_or("")).await?)
    }

    "list_templates", true,
    "List the five message templates (share, thank_you_email, reminder_email, payout_paid_email, portal_link_email) with subject, body, enabled, delay_hours and whether they are still the default. Variables: {nama} {produk} {situs} {link} {kode} {diskon_teman} {komisi} {portal} {sisa_slot} {jumlah} {jumlah_ajak}.",
    SiteArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&tular_core::Page::new(templates::list(&cx.state.db, &ctx).await?, None))
    }

    "update_template", false,
    "Override a message template by kind. Any of subject, body, enabled, delay_hours (hours after the purchase, for reminder_email). Plain text only.",
    UpdateTemplateArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&templates::upsert(&cx.state.db, &ctx, a.kind, a.input).await?)
    }

    "preview_template", true,
    "Render a template with sample data without saving. Pass subject/body to preview unsaved edits.",
    PreviewTemplateArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&templates::preview(&cx.state.db, &cx.state.cfg, &ctx, a.kind, Some(a.input)).await?)
    }

    "get_stats", true,
    "Site overview for a date range (default last 30 days): revenue, orders, discount_total, clicks, conversion_rate_bp (basis points), commission and payout totals, top affiliates, promo usage and a daily series. Money is minor units.",
    StatsArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::stats_overview(&cx.state, &ctx, a.from.as_deref(), a.to.as_deref()).await?)
    }

    "list_webhooks", true,
    "List webhooks (url, events, active). The signing secret is only returned by create_webhook.",
    SiteListArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        to_json(&svc::webhooks_list(&cx.state, &ctx, a.limit, a.cursor.as_deref()).await?)
    }

    "create_webhook", false,
    "Register a webhook (https URL on the hosted server; private and loopback addresses are refused). Returns the whsec_ signing secret. Deliveries carry Tular-Signature: t=<unix>,v1=<hex hmac_sha256(secret, \"<t>.<body>\")>.",
    CreateWebhookArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        let made = webhooks::create(&cx.state.db, &cx.state.cfg, &cx.state.secrets, &ctx, &a.url, a.events.unwrap_or_default()).await?;
        to_json(&made)
    }

    "delete_webhook", false,
    "Delete a webhook by id.",
    IdArgs, |cx, a| {
        let ctx = site_ctx(cx, a.site.as_deref()).await?;
        webhooks::delete(&cx.state.db, &ctx, &a.id).await?;
        Ok(json!({"deleted": true, "id": a.id}))
    }
}

/// Run a tool and shape the result: JSON text (plus structured content) or a tool error with the
/// REST error body.
pub async fn call(cx: &McpCaller, name: &str, args: Value) -> CallToolResult {
    match dispatch(cx, name, args).await {
        Ok(v) => {
            let text = serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
            let mut res = CallToolResult::success(vec![ContentBlock::text(text)]);
            if v.is_object() {
                res.structured_content = Some(v);
            }
            res
        }
        Err(e) => {
            let body = json!({"error": {"code": e.code, "message": e.message, "field": e.field}});
            CallToolResult::error(vec![ContentBlock::text(body.to_string())])
        }
    }
}

// ------------------------------------------------------------------ prompt

pub fn launch_promo_prompt() -> Prompt {
    let arg = |name: &str, desc: &str| {
        PromptArgument::new(name)
            .with_description(desc)
            .with_required(true)
    };
    Prompt::new(
        "launch_promo",
        Some(
            "Plan and set up an early bird promo, a community code and a referral program for a product.",
        ),
        Some(vec![
            arg("product", "Product name, for example \"Kelas AI\""),
            arg("normal_price", "Normal price in rupiah, for example 499000"),
            arg(
                "early_bird_price",
                "Early bird unit price in rupiah, for example 199000",
            ),
            arg(
                "early_bird_slots",
                "How many early bird slots, for example 50",
            ),
            arg(
                "community_code",
                "Community promo code, for example KOMUNITAS",
            ),
            arg(
                "community_discount_percent",
                "Community discount in percent, for example 10",
            ),
        ]),
    )
}

pub fn launch_promo_result(args: &JsonObject) -> GetPromptResult {
    let get = |k: &str, d: &str| -> String {
        args.get(k)
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| d.to_string())
    };
    let product = get("product", "Produk");
    let normal = get("normal_price", "499000");
    let eb_price = get("early_bird_price", "199000");
    let slots = get("early_bird_slots", "50");
    let code = get("community_code", "KOMUNITAS");
    let pct = get("community_discount_percent", "10");
    let bp = pct
        .trim()
        .trim_end_matches('%')
        .parse::<f64>()
        .map(|p| (p * 100.0).round() as i64)
        .unwrap_or(1000);
    let text = format!(
        "Set up a launch for \"{product}\" on Tular. Amounts are integer rupiah, percent values are basis points.\n\n\
1. Call `whoami`, then `list_sites`. Pick the site (or `create_site`). Pass its slug as `site` below.\n\
2. `upsert_product` with sku \"{sku}\", name \"{product}\", price {normal}.\n\
3. `create_promo` early bird: name \"Early bird\", kind \"auto\", discount_type \"fixed_price\", value {eb_price}, slots_total {slots}, product_skus [\"{sku}\"], stackable true, priority 10.\n\
4. `create_promo` community: name \"Komunitas\", kind \"code\", discount_type \"percent\", value {bp}, stackable true, code \"{code}\".\n\
5. `update_program` with l1_type \"percent\", l1_value 2000, l2_type \"percent\", l2_value 500, buyer_discount_type \"percent\", buyer_discount_value 1000, hold_days 14, min_payout 50000.\n\
6. `create_api_key` kind \"pk\" for the widget and kind \"sk\" for your server. Show the raw keys once.\n\
7. Check the result with `quote` (items [{{sku: \"{sku}\", qty: 1}}], code \"{code}\") and expect {eb_price} minus the community discount.\n\
8. Tell the user how to wire checkout: `quote` with reserve true and a checkout_ref before payment, then `record_conversion` with the quote_id and order_id after payment.\n\
Read the tular://docs/integration resource for the widget snippet.",
        sku = sku_of(&product),
    );
    GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
        .with_description("Early bird + community code + referral program launch plan")
}

fn sku_of(product: &str) -> String {
    let s = tular_core::sites::slugify(product);
    if s.is_empty() {
        "produk".to_string()
    } else {
        s
    }
}
