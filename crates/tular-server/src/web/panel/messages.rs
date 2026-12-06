//! `/panel/s/{slug}/messages`: message templates with live preview.
use super::{Cx, Nav, Q, csrf, done, failed};
use crate::{
    app::AppState,
    error::{AppError, AppResult},
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use tular_core::{Error, Locale, Tr};
use tular_referral::{TemplateInput, TemplateKind, templates};

pub struct Item {
    pub kind: &'static str,
    pub title: String,
    pub help: String,
    pub has_subject: bool,
    pub has_delay: bool,
    pub subject: String,
    pub body: String,
    pub delay_hours: String,
    pub enabled: bool,
    pub is_default: bool,
    pub preview_html: String,
}

#[derive(Template)]
#[template(path = "panel/messages.html")]
struct MessagesPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    site_lang: String,
    var_example: String,
    vars: Vec<String>,
    items: Vec<Item>,
}

#[derive(Template)]
#[template(path = "panel/message_preview.html")]
struct Preview {
    subject: String,
    body: String,
}

fn meta(tr: Tr, kind: TemplateKind) -> (String, String) {
    let k = match kind {
        TemplateKind::Share => "share",
        TemplateKind::ThankYouEmail => "thank_you",
        TemplateKind::ReminderEmail => "reminder",
        TemplateKind::PayoutPaidEmail => "payout_paid",
        TemplateKind::PortalLinkEmail => "portal_link",
    };
    (
        tr.t(&format!("panel.messages.{k}.title")),
        tr.t(&format!("panel.messages.{k}.help")),
    )
}

/// Template variables as written in the site language: Indonesian names for an `id` site,
/// English names for an `en` site (the engine accepts both everywhere).
fn variables(site_locale: Locale) -> Vec<String> {
    let names: [&str; 11] = if site_locale == Locale::En {
        [
            "name",
            "product",
            "site",
            "link",
            "code",
            "friend_discount",
            "commission",
            "portal",
            "slots_left",
            "amount",
            "referred_count",
        ]
    } else {
        [
            "nama",
            "produk",
            "situs",
            "link",
            "kode",
            "diskon_teman",
            "komisi",
            "portal",
            "sisa_slot",
            "jumlah",
            "jumlah_ajak",
        ]
    };
    names.iter().map(|n| format!("{{{n}}}")).collect()
}

fn kind_of(s: &str) -> AppResult<TemplateKind> {
    TemplateKind::ALL
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or_else(|| AppError::from(Error::NotFound))
}

fn render_preview(subject: String, body: String) -> AppResult<String> {
    Ok(Preview { subject, body }.render()?)
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "messages", &q).await?;
    let tr = cx.tr;
    let list = templates::list(&state.db, &cx.ctx).await?;
    let mut items = Vec::new();
    for t in list {
        let pv = templates::preview(&state.db, &state.cfg, &cx.ctx, t.kind, None).await?;
        let (title, help) = meta(tr, t.kind);
        items.push(Item {
            kind: t.kind.as_str(),
            title,
            help,
            has_subject: t.kind != TemplateKind::Share,
            has_delay: t.kind == TemplateKind::ReminderEmail,
            subject: t.subject.clone(),
            body: t.body.clone(),
            delay_hours: t.delay_hours.to_string(),
            enabled: t.enabled,
            is_default: t.is_default,
            preview_html: render_preview(pv.subject, pv.body)?,
        });
    }
    let site_locale = cx.site().locale;
    let vars = variables(site_locale);
    Ok(render(MessagesPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        site_lang: site_locale.label().to_string(),
        var_example: vars.first().cloned().unwrap_or_default(),
        vars,
        items,
    })?
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct MsgPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    subject: Option<String>,
    #[serde(default)]
    body: String,
    delay_hours: Option<String>,
    enabled: Option<String>,
}

impl MsgPost {
    fn input(&self) -> TemplateInput {
        TemplateInput {
            subject: self.subject.clone(),
            body: Some(self.body.clone()),
            enabled: Some(self.enabled.is_some()),
            delay_hours: self
                .delay_hours
                .as_deref()
                .and_then(|d| d.trim().parse::<i64>().ok()),
        }
    }
}

pub async fn save(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, kind)): Path<(String, String)>,
    Form(p): Form<MsgPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "messages", &Q::default()).await?;
    let kind = kind_of(&kind)?;
    let back = format!("/panel/s/{}/messages", cx.site().slug);
    match templates::upsert(&state.db, &cx.ctx, kind, p.input()).await {
        Ok(_) => Ok(done(&back, "saved")),
        Err(e) => failed(&back, e),
    }
}

/// htmx fragment for the live preview.
pub async fn preview(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, kind)): Path<(String, String)>,
    Form(p): Form<MsgPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "messages", &Q::default()).await?;
    let kind = kind_of(&kind)?;
    match templates::preview(&state.db, &state.cfg, &cx.ctx, kind, Some(p.input())).await {
        Ok(r) => Ok(Html(render_preview(r.subject, r.body)?).into_response()),
        Err(Error::Validation { .. }) => Ok(Html(format!(
            "<p class=\"field-error\" role=\"alert\">{}</p>",
            cx.tr.t("panel.messages.invalid")
        ))
        .into_response()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn reset(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, kind)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "messages", &Q::default()).await?;
    let kind = kind_of(&kind)?;
    let back = format!("/panel/s/{}/messages", cx.site().slug);
    match templates::reset(&state.db, &cx.ctx, kind).await {
        Ok(()) => Ok(done(&back, "reset")),
        Err(e) => failed(&back, e),
    }
}
