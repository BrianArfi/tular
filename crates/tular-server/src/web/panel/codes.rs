//! `/panel/s/{slug}/codes`: promo codes (single, bulk) and enable / disable.
use super::{Cx, Errors, Nav, Opt, Q, csrf, done, failed, opt, opt_str, parse_opt_i64, status};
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
use std::collections::HashMap;
use tular_core::{Tr, limits};
use tular_promo::{CodeKind, CodeStatus, NewCodes, PromoKind, codes, promos};

pub struct CodeRow {
    pub id: String,
    pub code: String,
    pub promo_name: String,
    pub uses: String,
    pub status_label: String,
    pub status_tone: &'static str,
    pub toggle_to: &'static str,
    pub toggle_label: String,
}

#[derive(Default, Clone)]
pub struct CodeForm {
    pub promo_id: String,
    pub code: String,
    pub count: String,
    pub prefix: String,
    pub max_uses: String,
}

#[derive(Template)]
#[template(path = "panel/codes.html")]
struct CodesPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    rows: Vec<CodeRow>,
    next: Option<String>,
    keep: String,
    filter_name: String,
    promos: Vec<Opt>,
    form: CodeForm,
    errors: Errors,
    bulk_hint: String,
}

async fn build(
    state: &AppState,
    cx: Cx,
    q: &Q,
    form: CodeForm,
    errors: Errors,
) -> AppResult<Response> {
    let tr = cx.tr;
    let all = promos::list(&state.db, &cx.ctx, None).await?;
    let names: HashMap<String, String> =
        all.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
    let promo_opts: Vec<Opt> = all
        .iter()
        .filter(|p| p.kind == PromoKind::Code)
        .map(|p| opt(&p.id, &p.name))
        .collect();
    let filter = q.promo.clone().filter(|p| names.contains_key(p));
    let page = codes::list(
        &state.db,
        &cx.ctx,
        filter.as_deref(),
        Some(CodeKind::Promo),
        50,
        q.cursor.as_deref(),
    )
    .await?;
    let rows = page
        .data
        .iter()
        .map(|c| {
            let active = c.status == CodeStatus::Active;
            CodeRow {
                id: c.id.clone(),
                code: c.code.clone(),
                promo_name: c
                    .promo_id
                    .as_ref()
                    .and_then(|p| names.get(p).cloned())
                    .unwrap_or_default(),
                uses: match c.max_uses {
                    Some(m) => format!("{} / {m}", c.uses),
                    None => c.uses.to_string(),
                },
                status_label: status::code(tr, active).0,
                status_tone: status::code(tr, active).1,
                toggle_to: if active { "disabled" } else { "active" },
                toggle_label: tr.t(if active {
                    "panel.codes.disable"
                } else {
                    "panel.codes.enable"
                }),
            }
        })
        .collect();
    let bulk_ok = limits::for_plan(tular_core::accounts::effective_plan(
        &cx.ctx.account,
        &state.cfg,
    ))
    .bulk_codes;
    let mut form = form;
    if form.promo_id.is_empty() {
        form.promo_id = filter
            .clone()
            .filter(|f| promo_opts.iter().any(|o| &o.value == f))
            .unwrap_or_else(|| {
                promo_opts
                    .first()
                    .map(|o| o.value.clone())
                    .unwrap_or_default()
            });
    }
    let page_out = CodesPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        rows,
        next: page.next_cursor,
        keep: filter
            .as_ref()
            .map(|f| format!("&promo={f}"))
            .unwrap_or_default(),
        filter_name: filter
            .as_ref()
            .and_then(|f| names.get(f).cloned())
            .unwrap_or_default(),
        promos: promo_opts,
        form,
        errors,
        bulk_hint: tr.t(if bulk_ok {
            "panel.codes.bulk_ok"
        } else {
            "panel.codes.bulk_locked"
        }),
    };
    Ok(render(page_out)?.into_response())
}

pub async fn list(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "codes", &q).await?;
    let errors = Errors::new(cx.tr);
    build(&state, cx, &q, CodeForm::default(), errors).await
}

#[derive(Deserialize, Default)]
pub struct CodePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    promo_id: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    count: String,
    #[serde(default)]
    prefix: String,
    #[serde(default)]
    max_uses: String,
}

pub async fn create(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<CodePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "codes", &Q::default()).await?;
    let form = CodeForm {
        promo_id: p.promo_id.trim().into(),
        code: p.code.trim().into(),
        count: p.count.trim().into(),
        prefix: p.prefix.trim().into(),
        max_uses: p.max_uses.trim().into(),
    };
    let tr = cx.tr;
    let mut errors = Errors::new(tr);
    if form.promo_id.is_empty() {
        errors.add("promo_id", &tr.t("panel.codes.pick_promo"));
    }
    let count = match parse_opt_i64(&form.count) {
        Ok(v) => v,
        Err(()) => {
            errors.add("count", &tr.t("panel.v.int"));
            None
        }
    };
    let max_uses = match parse_opt_i64(&form.max_uses) {
        Ok(v) => v,
        Err(()) => {
            errors.add("max_uses", &tr.t("panel.v.int_or_empty"));
            None
        }
    };
    if !errors.any() {
        let input = NewCodes {
            promo_id: form.promo_id.clone(),
            code: opt_str(&form.code),
            count,
            prefix: opt_str(&form.prefix),
            max_uses,
        };
        match codes::create(&state.db, &state.cfg, &cx.ctx, input).await {
            Ok(_) => {
                return Ok(done(
                    &format!("/panel/s/{}/codes", cx.site().slug),
                    "created",
                ));
            }
            Err(e) => errors.absorb(e, "code")?,
        }
    }
    let mut res = build(&state, cx, &Q::default(), form, errors).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct StatusPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    to: String,
}

pub async fn set_status(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<StatusPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "codes", &Q::default()).await?;
    let to = if p.to == "disabled" {
        CodeStatus::Disabled
    } else {
        CodeStatus::Active
    };
    let back = format!("/panel/s/{}/codes", cx.site().slug);
    match codes::set_status(&state.db, &cx.ctx, &id, to).await {
        Ok(_) => Ok(done(&back, "status")),
        Err(e) => failed(&back, e),
    }
}
