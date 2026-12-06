//! `/panel/s/{slug}/settings`: site settings, language, own SMTP and products.
use super::{Cx, Errors, FlashMsg, Nav, Opt, Q, csrf, done, failed, opt, parse_money};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::{collections::HashMap, sync::Mutex};
use tular_core::{
    Error, Locale, Secrets, Site, Tr, accounts, limits,
    mail::{self, Email, Mailer},
    netguard,
    products::{self, ProductInput},
    sites::{self, SitePatch},
    time,
};

#[derive(Default, Clone)]
pub struct SiteForm {
    pub name: String,
    pub url: String,
    pub timezone: String,
    pub allowed_origins: String,
    pub branding: bool,
    pub locale: String,
}

#[derive(Default, Clone)]
pub struct ProductForm {
    pub sku: String,
    pub name: String,
    pub price: String,
    pub active: bool,
}

pub struct ProductRow {
    pub sku: String,
    pub name: String,
    pub price: String,
    pub active: bool,
    pub delete_action: String,
}

/// State of the own-SMTP card. The password is never part of it: `url` is always masked.
#[derive(Default, Clone)]
pub struct SmtpCard {
    pub has_smtp: bool,
    pub url: String,
    pub from: String,
    pub errors: Errors,
    /// `(kind, text)` shown above the form: ok | error.
    pub notice: Option<(&'static str, String)>,
}

impl SmtpCard {
    fn stored(secrets: &Secrets, site: &Site) -> Self {
        match sites::smtp_view(secrets, site) {
            Some(v) => SmtpCard {
                has_smtp: true,
                url: v.masked_url,
                from: v.from.unwrap_or_default(),
                ..Default::default()
            },
            None => SmtpCard::default(),
        }
    }
}

/// A typed SMTP URL made safe to show again: password masked, or the whole value dropped when it
/// does not parse (it could still contain a password).
fn masked_input(raw: &str) -> String {
    match url::Url::parse(raw.trim()) {
        Ok(mut u) if u.password().is_some() => {
            let _ = u.set_password(Some(sites::SMTP_MASK));
            u.to_string()
        }
        Ok(u) => u.to_string(),
        Err(_) => String::new(),
    }
}

#[derive(Template)]
#[template(path = "panel/settings.html")]
struct SettingsPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    lang_options: Vec<Opt>,
    smtp: SmtpCard,
    smtp_delete_action: String,
    account_email: String,
    form: SiteForm,
    errors: Errors,
    can_unbrand: bool,
    currency: String,
    products: Vec<ProductRow>,
    pform: ProductForm,
    product_errors: Errors,
}

fn lang_options() -> Vec<Opt> {
    Locale::ALL
        .iter()
        .map(|l| opt(l.as_str(), l.label()))
        .collect()
}

async fn build(
    state: &AppState,
    cx: Cx,
    form: Option<SiteForm>,
    errors: Errors,
    pform: ProductForm,
    product_errors: Errors,
    smtp: Option<SmtpCard>,
) -> AppResult<Response> {
    let site = cx.site().clone();
    let tr = Tr::new(cx.ctx.account.locale);
    let plan = accounts::effective_plan(&cx.ctx.account, &state.cfg);
    let list = products::list(&state.db, &cx.ctx).await?;
    let form = form.unwrap_or_else(|| SiteForm {
        name: site.name.clone(),
        url: site.url.clone(),
        timezone: site.timezone.clone(),
        allowed_origins: site.allowed_origins.join("\n"),
        branding: site.branding,
        locale: site.locale.as_str().to_string(),
    });
    let smtp = smtp.unwrap_or_else(|| SmtpCard::stored(&state.secrets, &site));
    let rows = list
        .iter()
        .map(|p| ProductRow {
            sku: p.sku.clone(),
            name: p.name.clone(),
            price: super::fmt_money(&site, p.price),
            active: p.active,
            delete_action: format!("/panel/s/{}/settings/products/{}/delete", site.slug, p.id),
        })
        .collect();
    Ok(render(SettingsPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        lang_options: lang_options(),
        smtp,
        account_email: cx.ctx.account.email.clone(),
        smtp_delete_action: format!("/panel/s/{}/settings/smtp/delete", site.slug),
        form,
        errors,
        can_unbrand: limits::for_plan(plan).remove_branding,
        currency: site.currency.clone(),
        products: rows,
        pform,
        product_errors,
    })?
    .into_response())
}

fn blank_product() -> ProductForm {
    ProductForm {
        active: true,
        ..Default::default()
    }
}

/// Flash for the own-SMTP actions, in the account's language.
fn smtp_flash(tr: Tr, code: &str) -> Option<FlashMsg> {
    let key = match code {
        "smtp_saved" => "settings.smtp.saved",
        "smtp_removed" => "settings.smtp.removed",
        _ => return None,
    };
    Some(FlashMsg {
        kind: "ok",
        text: tr.t(key),
    })
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let mut cx = Cx::open(&state, &user, &slug, "settings", &q).await?;
    if let Some(f) =
        q.ok.as_deref()
            .and_then(|c| smtp_flash(Tr::new(user.account.locale), c))
    {
        cx.nav.flash = Some(f);
    }
    build(
        &state,
        cx,
        None,
        Errors::default(),
        blank_product(),
        Errors::default(),
        None,
    )
    .await
}

#[derive(Deserialize, Default)]
pub struct SitePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    timezone: String,
    #[serde(default)]
    allowed_origins: String,
    branding: Option<String>,
    #[serde(default)]
    locale: String,
}

pub async fn save(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<SitePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let tr = Tr::new(user.account.locale);
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let plan = accounts::effective_plan(&cx.ctx.account, &state.cfg);
    let can_unbrand = limits::for_plan(plan).remove_branding;
    let form = SiteForm {
        name: p.name.trim().into(),
        url: p.url.trim().into(),
        timezone: p.timezone.trim().into(),
        allowed_origins: p.allowed_origins.clone(),
        branding: p.branding.is_some() || !can_unbrand,
        locale: p.locale.trim().to_string(),
    };
    let mut errors = Errors::default();
    if form.name.is_empty() {
        errors.add("name", &tr.t("settings.site.err_name"));
    }
    if form.url.is_empty() {
        errors.add("url", &tr.t("settings.site.err_url"));
    }
    if !errors.any() {
        let origins: Vec<String> = form
            .allowed_origins
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let patch = SitePatch {
            name: Some(form.name.clone()),
            url: Some(form.url.clone()),
            allowed_origins: Some(origins),
            branding: if can_unbrand {
                Some(form.branding)
            } else {
                None
            },
            timezone: if form.timezone.is_empty() {
                None
            } else {
                Some(form.timezone.clone())
            },
            locale: Locale::parse(&form.locale),
        };
        match sites::update(&state.db, &state.cfg, &cx.ctx, patch).await {
            Ok(_) => {
                return Ok(done(
                    &format!("/panel/s/{}/settings", cx.site().slug),
                    "saved",
                ));
            }
            Err(e) => errors.absorb(e, "url")?,
        }
    }
    let mut res = build(
        &state,
        cx,
        Some(form),
        errors,
        blank_product(),
        Errors::default(),
        None,
    )
    .await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct ProductPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    sku: String,
    #[serde(default)]
    product_name: String,
    #[serde(default)]
    price: String,
    active: Option<String>,
}

pub async fn product(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<ProductPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let tr = Tr::new(user.account.locale);
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let pform = ProductForm {
        sku: p.sku.trim().into(),
        name: p.product_name.trim().into(),
        price: p.price.trim().into(),
        active: p.active.is_some(),
    };
    let mut errors = Errors::default();
    if pform.sku.is_empty() {
        errors.add("sku", &tr.t("settings.products.err_sku"));
    }
    if pform.name.is_empty() {
        errors.add("product_name", &tr.t("settings.products.err_name"));
    }
    let price = parse_money(cx.site(), &pform.price);
    if price.is_none() {
        errors.add("price", &tr.t("settings.products.err_price"));
    }
    if let (Some(price), false) = (price, errors.any()) {
        let input = ProductInput {
            sku: pform.sku.clone(),
            name: pform.name.clone(),
            price,
            active: Some(pform.active),
        };
        match products::upsert(&state.db, &cx.ctx, input).await {
            Ok(_) => {
                return Ok(done(
                    &format!("/panel/s/{}/settings", cx.site().slug),
                    "saved",
                ));
            }
            Err(e) => {
                errors.absorb(e, "sku")?;
                errors.rename("name", "product_name");
            }
        }
    }
    let mut res = build(&state, cx, None, Errors::default(), pform, errors, None).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn product_delete(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let back = format!("/panel/s/{}/settings", cx.site().slug);
    match products::delete(&state.db, &cx.ctx, &id).await {
        Ok(()) => Ok(done(&back, "deleted")),
        Err(e) => failed(&back, e),
    }
}

#[derive(Deserialize, Default)]
pub struct SmtpPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    smtp_url: String,
    #[serde(default)]
    mail_from: String,
}

/// Engine error code of an own-SMTP save, in the account's language.
fn smtp_error_text(tr: Tr, code: &str) -> String {
    tr.t(match code {
        "blocked_destination" => "settings.smtp.err_blocked",
        "unresolvable_host" => "settings.smtp.err_resolve",
        "invalid_mail_from" => "settings.smtp.err_from",
        "invalid_smtp_url" => "settings.smtp.err_url",
        _ => "settings.smtp.err_url",
    })
}

pub async fn smtp_save(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<SmtpPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let tr = Tr::new(user.account.locale);
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let from = (!p.mail_from.trim().is_empty()).then(|| p.mail_from.trim().to_string());
    match sites::set_smtp(
        &state.db,
        &state.cfg,
        &state.secrets,
        &cx.ctx,
        &p.smtp_url,
        from.as_deref(),
    )
    .await
    {
        Ok(_) => Ok(done(
            &format!("/panel/s/{}/settings", cx.site().slug),
            "smtp_saved",
        )),
        Err(Error::Validation { field, code, .. }) => {
            let mut card = SmtpCard {
                has_smtp: cx.site().has_smtp(),
                url: masked_input(&p.smtp_url),
                from: p.mail_from.trim().to_string(),
                ..Default::default()
            };
            let text = if code == "invalid_smtp_url" && p.smtp_url.contains(sites::SMTP_MASK) {
                tr.t("settings.smtp.err_password")
            } else {
                smtp_error_text(tr, &code)
            };
            card.errors.add(
                if field.as_deref() == Some("mail_from") {
                    "mail_from"
                } else {
                    "smtp_url"
                },
                &text,
            );
            let mut res = build(
                &state,
                cx,
                None,
                Errors::default(),
                blank_product(),
                Errors::default(),
                Some(card),
            )
            .await?;
            *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
            Ok(res)
        }
        Err(e) => Err(e.into()),
    }
}

pub async fn smtp_delete(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let back = format!("/panel/s/{}/settings", cx.site().slug);
    match sites::clear_smtp(&state.db, &cx.ctx).await {
        Ok(_) => Ok(done(&back, "smtp_removed")),
        Err(e) => failed(&back, e),
    }
}

/// At most 3 test emails per site per 10 minutes (in memory, per process).
static TEST_MAILS: Mutex<Option<HashMap<String, Vec<i64>>>> = Mutex::new(None);

fn test_allowed(site_id: &str, now: i64) -> bool {
    let mut g = TEST_MAILS.lock().unwrap_or_else(|p| p.into_inner());
    let hits = g
        .get_or_insert_with(HashMap::new)
        .entry(site_id.to_string())
        .or_default();
    hits.retain(|t| now - *t < 600);
    if hits.len() >= 3 {
        return false;
    }
    hits.push(now);
    true
}

async fn send_test(state: &AppState, tr: Tr, cx: &Cx) -> Result<(), String> {
    let site = cx.site();
    let raw = sites::smtp_url(&state.secrets, site)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| tr.t("settings.smtp.test_none"))?;
    let parsed = mail::parse_smtp_url(&raw).map_err(|e| e.to_string())?;
    let from = mail::resolve_from(&parsed, site.mail_from.as_deref()).map_err(|e| e.to_string())?;
    netguard::check_host(
        &state.cfg,
        parsed.host_str().unwrap_or_default(),
        parsed.port().unwrap_or(0),
    )
    .await
    .map_err(|e| e.to_string())?;
    let mailer = mail::SmtpMailer::new(&raw, &from)
        .map_err(|e| mail::redact_smtp(&format!("{e:#}"), &parsed))?;
    mailer
        .send(Email {
            to: cx.ctx.account.email.clone(),
            subject: tr.t("settings.smtp.test_subject"),
            text: tr.tf1("settings.smtp.test_body", "site", &site.name),
        })
        .await
        .map_err(|e| mail::redact_smtp(&format!("{e:#}"), &parsed))
}

pub async fn smtp_test(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let tr = Tr::new(user.account.locale);
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let mut card = SmtpCard::stored(&state.secrets, cx.site());
    let mut status = StatusCode::OK;
    card.notice = Some(if !card.has_smtp {
        status = StatusCode::UNPROCESSABLE_ENTITY;
        ("error", tr.t("settings.smtp.test_none"))
    } else if !test_allowed(&cx.site().id, time::now()) {
        status = StatusCode::TOO_MANY_REQUESTS;
        ("error", tr.t("settings.smtp.test_rate"))
    } else {
        match send_test(&state, tr, &cx).await {
            Ok(()) => (
                "ok",
                tr.tf1("settings.smtp.test_ok", "email", &cx.ctx.account.email),
            ),
            Err(msg) => {
                status = StatusCode::UNPROCESSABLE_ENTITY;
                let msg: String = msg.chars().take(300).collect();
                ("error", tr.tf1("settings.smtp.test_fail", "error", &msg))
            }
        }
    });
    let mut res = build(
        &state,
        cx,
        None,
        Errors::default(),
        blank_product(),
        Errors::default(),
        Some(card),
    )
    .await?;
    *res.status_mut() = status;
    Ok(res)
}
