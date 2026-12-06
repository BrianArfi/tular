//! `/panel/s/{slug}/webhooks`: endpoints, delete, show secret.
use super::{Cx, Errors, Nav, Q, csrf, done, failed};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use std::collections::HashMap;
use tular_core::Tr;
use tular_referral::{webhooks, webhooks::KNOWN_EVENTS};

pub struct Row {
    pub id: String,
    pub url: String,
    pub events: String,
    pub delete_action: String,
}

pub struct EventOpt {
    pub key: String,
    pub label: String,
    pub on: bool,
}

#[derive(Template)]
#[template(path = "panel/webhooks.html")]
struct WebhooksPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    rows: Vec<Row>,
    events: Vec<EventOpt>,
    form_url: String,
    errors: Errors,
    shown_secret: Option<String>,
}

fn event_key(e: &str) -> String {
    e.replace('.', "_")
}

fn event_label(tr: Tr, e: &str) -> String {
    let key = format!("panel.webhooks.ev.{}", event_key(e));
    let label = tr.t(&key);
    if label == key {
        return e.to_string();
    }
    tr.tf2("panel.webhooks.event_label", "label", &label, "event", e)
}

async fn build(
    state: &AppState,
    cx: Cx,
    form_url: String,
    checked: Option<Vec<String>>,
    errors: Errors,
    shown_secret: Option<String>,
) -> AppResult<Response> {
    let list = webhooks::list(&state.db, &cx.ctx).await?;
    let slug = cx.site().slug.clone();
    let tr = cx.tr;
    let rows = list
        .iter()
        .map(|w| Row {
            id: w.id.clone(),
            url: w.url.clone(),
            events: if w.events.iter().any(|e| e == "*") {
                tr.t("panel.webhooks.all_events")
            } else {
                w.events.join(", ")
            },
            delete_action: format!("/panel/s/{slug}/webhooks/{}/delete", w.id),
        })
        .collect();
    let events = KNOWN_EVENTS
        .iter()
        .map(|e| EventOpt {
            key: event_key(e),
            label: event_label(tr, e),
            on: checked
                .as_ref()
                .map(|c| c.iter().any(|x| x == e))
                .unwrap_or(true),
        })
        .collect();
    let mut res = render(WebhooksPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        rows,
        events,
        form_url,
        errors,
        shown_secret,
    })?
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "webhooks", &q).await?;
    let errors = Errors::new(cx.tr);
    build(&state, cx, String::new(), None, errors, None).await
}

pub async fn create(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.get("_csrf").cloned())?;
    let cx = Cx::open(&state, &user, &slug, "webhooks", &Q::default()).await?;
    let url = p
        .get("url")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let chosen: Vec<String> = KNOWN_EVENTS
        .iter()
        .filter(|e| p.contains_key(&format!("event_{}", event_key(e))))
        .map(|e| e.to_string())
        .collect();
    let tr = cx.tr;
    let mut errors = Errors::new(tr);
    if url.is_empty() {
        errors.add("url", &tr.t("panel.webhooks.url_required"));
    }
    if chosen.is_empty() {
        errors.add("events", &tr.t("panel.webhooks.events_required"));
    }
    if !errors.any() {
        match webhooks::create(
            &state.db,
            &state.cfg,
            &state.secrets,
            &cx.ctx,
            &url,
            chosen.clone(),
        )
        .await
        {
            Ok(created) => {
                return build(
                    &state,
                    cx,
                    String::new(),
                    None,
                    Errors::new(tr),
                    Some(created.secret),
                )
                .await;
            }
            Err(e) => errors.absorb(e, "url")?,
        }
    }
    let mut res = build(&state, cx, url, Some(chosen), errors, None).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn delete(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "webhooks", &Q::default()).await?;
    let back = format!("/panel/s/{}/webhooks", cx.site().slug);
    match webhooks::delete(&state.db, &cx.ctx, &id).await {
        Ok(()) => Ok(done(&back, "deleted")),
        Err(e) => failed(&back, e),
    }
}

pub async fn secret(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "webhooks", &Q::default()).await?;
    let s = webhooks::secret(&state.db, &state.secrets, &cx.ctx, &id).await?;
    let errors = Errors::new(cx.tr);
    build(&state, cx, String::new(), None, errors, Some(s)).await
}
