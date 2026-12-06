//! `/panel/s/{slug}/promos`: list, create, edit, live slots fragment.
use super::{
    Cx, Errors, Nav, Opt, Q, csrf, done, local_value, money_input, opt, opt_str, parse_local,
    parse_money, parse_opt_i64, parse_percent, pct_label, percent_input, show_ts, status,
};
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
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use tular_core::{Site, Tr, products, time};
use tular_promo::{
    DiscountType, NewPromo, Promo, PromoKind, PromoPatch, PromoStatus, Slots, promos,
};

pub struct PromoRowView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub codes: String,
    pub discount: String,
    pub limited: bool,
    pub slot_text: String,
    pub w: i64,
    pub tone: &'static str,
    pub window: String,
    pub status_label: String,
    pub status_tone: &'static str,
}

#[derive(Template)]
#[template(path = "panel/promos.html")]
struct ListPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    rows: Vec<PromoRowView>,
    new_href: String,
}

fn discount_label(tr: Tr, site: &Site, p: &Promo) -> String {
    let money = |v: i64| super::money_tr(tr, site, v);
    match p.discount_type {
        DiscountType::Percent => {
            let base = pct_label(tr, p.value);
            match p.max_discount {
                Some(m) => tr.tf2(
                    "panel.promos.discount.max",
                    "pct",
                    &base,
                    "amount",
                    &money(m),
                ),
                None => base,
            }
        }
        DiscountType::Fixed => tr.tf1("panel.promos.discount.fixed", "amount", &money(p.value)),
        DiscountType::FixedPrice => tr.tf1(
            "panel.promos.discount.fixed_price",
            "amount",
            &money(p.value),
        ),
    }
}

fn status_view(tr: Tr, s: PromoStatus) -> (String, &'static str) {
    status::promo(tr, s)
}

fn bar(total: Option<i64>, remaining: Option<i64>) -> (bool, i64, &'static str) {
    match (total, remaining) {
        (Some(t), Some(r)) => {
            let taken = (t - r).clamp(0, t);
            let tone = if r == 0 {
                "full"
            } else if r * 5 <= t {
                "warn"
            } else {
                ""
            };
            (true, taken * 300 / t.max(1), tone)
        }
        _ => (false, 0, ""),
    }
}

fn window_text(tr: Tr, site: &Site, p: &Promo) -> String {
    let f = |s: &Option<String>| {
        s.as_deref()
            .and_then(|s| time::parse_rfc3339(s).ok())
            .map(|t| show_ts(tr, site, t))
    };
    match (f(&p.starts_at), f(&p.ends_at)) {
        (Some(a), Some(b)) => tr.tf2("panel.promos.window.range", "a", &a, "b", &b),
        (Some(a), None) => tr.tf1("panel.promos.window.from", "a", &a),
        (None, Some(b)) => tr.tf1("panel.promos.window.until", "b", &b),
        (None, None) => tr.t("panel.promos.window.none"),
    }
}

pub async fn list(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "promos", &q).await?;
    let all = promos::list(&state.db, &cx.ctx, None).await?;
    let site = cx.site();
    let tr = cx.tr;
    let rows = all
        .iter()
        .map(|p| {
            let (limited, w, tone) = bar(p.slots_total, p.slots_remaining);
            let (status_label, status_tone) = status_view(tr, p.status);
            PromoRowView {
                id: p.id.clone(),
                name: p.name.clone(),
                kind: tr.t(match p.kind {
                    PromoKind::Auto => "panel.promos.kind.auto",
                    PromoKind::Code => "panel.promos.kind.code",
                }),
                codes: p.codes.join(", "),
                discount: discount_label(tr, site, p),
                limited,
                slot_text: match (p.slots_total, p.slots_remaining) {
                    (Some(t), Some(r)) => tr.tf2(
                        "panel.slots.left",
                        "rem",
                        &r.to_string(),
                        "total",
                        &t.to_string(),
                    ),
                    _ => String::new(),
                },
                w,
                tone,
                window: window_text(tr, site, p),
                status_label,
                status_tone,
            }
        })
        .collect();
    let new_href = format!("/panel/s/{}/promos/new", site.slug);
    Ok(render(ListPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        rows,
        new_href,
    })?
    .into_response())
}

// ---------------------------------------------------------------- form

#[derive(Default, Clone)]
pub struct PromoForm {
    pub name: String,
    pub kind: String,
    pub discount_type: String,
    pub value: String,
    pub max_discount: String,
    pub min_subtotal: String,
    pub per_customer_limit: String,
    pub slots_total: String,
    pub priority: String,
    pub starts_at: String,
    pub ends_at: String,
    pub product_skus: String,
    pub stackable: bool,
    pub code: String,
    pub status: String,
}

impl PromoForm {
    fn blank() -> Self {
        Self {
            kind: "auto".into(),
            discount_type: "percent".into(),
            priority: "100".into(),
            stackable: true,
            status: "active".into(),
            ..Default::default()
        }
    }

    fn from_promo(tr: Tr, site: &Site, p: &Promo) -> Self {
        let value = match p.discount_type {
            DiscountType::Percent => percent_input(tr, p.value),
            _ => money_input(tr, site, p.value),
        };
        let ts = |s: &Option<String>| {
            local_value(site, s.as_deref().and_then(|s| time::parse_rfc3339(s).ok()))
        };
        Self {
            name: p.name.clone(),
            kind: match p.kind {
                PromoKind::Auto => "auto",
                PromoKind::Code => "code",
            }
            .into(),
            discount_type: p.discount_type.as_str().into(),
            value,
            max_discount: p
                .max_discount
                .map(|v| money_input(tr, site, v))
                .unwrap_or_default(),
            min_subtotal: money_input(tr, site, p.min_subtotal),
            per_customer_limit: p
                .per_customer_limit
                .map(|v| v.to_string())
                .unwrap_or_default(),
            slots_total: p.slots_total.map(|v| v.to_string()).unwrap_or_default(),
            priority: p.priority.to_string(),
            starts_at: ts(&p.starts_at),
            ends_at: ts(&p.ends_at),
            product_skus: p.product_skus.join(", "),
            stackable: p.stackable,
            code: String::new(),
            status: p.status.as_str().into(),
        }
    }
}

#[derive(Deserialize, Default)]
pub struct PromoPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    discount_type: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    max_discount: String,
    #[serde(default)]
    min_subtotal: String,
    #[serde(default)]
    per_customer_limit: String,
    #[serde(default)]
    slots_total: String,
    #[serde(default)]
    priority: String,
    #[serde(default)]
    starts_at: String,
    #[serde(default)]
    ends_at: String,
    #[serde(default)]
    product_skus: String,
    stackable: Option<String>,
    #[serde(default)]
    code: String,
    #[serde(default)]
    status: String,
}

impl PromoPost {
    fn form(&self) -> PromoForm {
        PromoForm {
            name: self.name.trim().into(),
            kind: self.kind.clone(),
            discount_type: self.discount_type.clone(),
            value: self.value.trim().into(),
            max_discount: self.max_discount.trim().into(),
            min_subtotal: self.min_subtotal.trim().into(),
            per_customer_limit: self.per_customer_limit.trim().into(),
            slots_total: self.slots_total.trim().into(),
            priority: self.priority.trim().into(),
            starts_at: self.starts_at.trim().into(),
            ends_at: self.ends_at.trim().into(),
            product_skus: self.product_skus.trim().into(),
            stackable: self.stackable.is_some(),
            code: self.code.trim().into(),
            status: self.status.clone(),
        }
    }
}

/// Parsed form: everything the engine needs, or inline errors.
struct Parsed {
    name: String,
    kind: PromoKind,
    discount_type: DiscountType,
    value: i64,
    max_discount: Option<i64>,
    min_subtotal: i64,
    per_customer_limit: Option<i64>,
    slots_total: Option<i64>,
    priority: i64,
    starts_at: Option<i64>,
    ends_at: Option<i64>,
    skus: Vec<String>,
    stackable: bool,
}

fn parse_form(tr: Tr, site: &Site, f: &PromoForm, errors: &mut Errors) -> Option<Parsed> {
    if f.name.is_empty() {
        errors.add("name", &tr.t("panel.v.name_required"));
    }
    let kind = match f.kind.as_str() {
        "code" => PromoKind::Code,
        _ => PromoKind::Auto,
    };
    let discount_type = match f.discount_type.as_str() {
        "fixed" => DiscountType::Fixed,
        "fixed_price" => DiscountType::FixedPrice,
        _ => DiscountType::Percent,
    };
    let value = if f.value.is_empty() {
        errors.add("value", &tr.t("panel.v.value_required"));
        0
    } else if discount_type == DiscountType::Percent {
        match parse_percent(&f.value) {
            Some(v) if v > 0 => v,
            _ => {
                errors.add("value", &tr.t("panel.v.percent_range"));
                0
            }
        }
    } else {
        match parse_money(site, &f.value) {
            Some(v) => v,
            None => {
                errors.add("value", &tr.t("panel.v.amount_example"));
                0
            }
        }
    };
    let money_opt = |raw: &str, field: &str, errors: &mut Errors| -> Option<i64> {
        if raw.trim().is_empty() {
            return None;
        }
        match parse_money(site, raw) {
            Some(v) => Some(v),
            None => {
                errors.add(field, &tr.t("panel.v.amount"));
                None
            }
        }
    };
    let max_discount = money_opt(&f.max_discount, "max_discount", errors);
    let min_subtotal = money_opt(&f.min_subtotal, "min_subtotal", errors).unwrap_or(0);
    let int_opt = |raw: &str, field: &str, min: i64, errors: &mut Errors| -> Option<i64> {
        match parse_opt_i64(raw) {
            Ok(Some(v)) if v >= min => Some(v),
            Ok(None) => None,
            _ => {
                errors.add(field, &tr.t("panel.v.int_or_empty"));
                None
            }
        }
    };
    let per_customer_limit = int_opt(&f.per_customer_limit, "per_customer_limit", 1, errors);
    let slots_total = int_opt(&f.slots_total, "slots_total", 1, errors);
    let priority = match parse_opt_i64(&f.priority) {
        Ok(Some(v)) => v,
        Ok(None) => 100,
        Err(()) => {
            errors.add("priority", &tr.t("panel.v.int"));
            100
        }
    };
    let when = |raw: &str, field: &str, errors: &mut Errors| -> Option<i64> {
        match parse_local(site, raw) {
            Ok(v) => v,
            Err(()) => {
                errors.add(field, &tr.t("panel.v.date"));
                None
            }
        }
    };
    let starts_at = when(&f.starts_at, "starts_at", errors);
    let ends_at = when(&f.ends_at, "ends_at", errors);
    if let (Some(a), Some(b)) = (starts_at, ends_at)
        && b <= a
    {
        errors.add("ends_at", &tr.t("panel.err.invalid_window"));
    }
    let skus: Vec<String> = f
        .product_skus
        .split([',', '\n', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if errors.any() {
        return None;
    }
    Some(Parsed {
        name: f.name.clone(),
        kind,
        discount_type,
        value,
        max_discount: if discount_type == DiscountType::Percent {
            max_discount
        } else {
            None
        },
        min_subtotal,
        per_customer_limit,
        slots_total,
        priority,
        starts_at,
        ends_at,
        skus,
        stackable: f.stackable,
    })
}

#[derive(Template)]
#[template(path = "panel/promo_form.html")]
struct FormPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    heading: String,
    submit_label: String,
    action: String,
    is_new: bool,
    promo_id: String,
    form: PromoForm,
    errors: Errors,
    kinds: Vec<Opt>,
    types: Vec<Opt>,
    statuses: Vec<Opt>,
    start_hint: String,
    products_hint: String,
    slots_html: String,
    uses_text: String,
}

#[derive(Template)]
#[template(path = "panel/slots_fragment.html")]
struct SlotsFragment {
    tr: Tr,
    limited: bool,
    remaining: String,
    total: String,
    used: String,
    held: String,
    w: i64,
    text: String,
    tone: &'static str,
}

fn slots_fragment(tr: Tr, s: &Slots) -> AppResult<String> {
    let (limited, w, tone) = bar(s.slots_total, s.remaining);
    let remaining = s.remaining.unwrap_or(0);
    let total = s.slots_total.unwrap_or(0);
    Ok(SlotsFragment {
        tr,
        limited,
        remaining: tr.int(remaining),
        total: tr.int(total),
        used: tr.int(s.slots_used),
        held: tr.int(s.slots_held),
        w,
        text: tr.tf2(
            "panel.slots.left",
            "rem",
            &remaining.to_string(),
            "total",
            &total.to_string(),
        ),
        tone,
    }
    .render()?)
}

async fn form_page(
    state: &AppState,
    cx: Cx,
    promo: Option<&Promo>,
    form: PromoForm,
    errors: Errors,
) -> AppResult<Response> {
    let site = cx.site().clone();
    let tr = cx.tr;
    let skus: Vec<String> = products::list(&state.db, &cx.ctx)
        .await?
        .into_iter()
        .filter(|p| p.active)
        .map(|p| p.sku)
        .collect();
    let products_hint = if skus.is_empty() {
        tr.t("panel.promos.f.products_hint")
    } else {
        tr.tf1(
            "panel.promos.f.products_hint_skus",
            "skus",
            &skus.join(", "),
        )
    };
    let (slots_html, uses_text) = match promo {
        Some(p) => {
            let s = promos::slots(&state.db, &cx.ctx, &p.id).await?;
            let st = promos::stats(&state.db, &cx.ctx, &p.id).await?;
            (
                slots_fragment(tr, &s)?,
                tr.tf(
                    "panel.promos.uses_text",
                    &[
                        ("n", &tr.int(st.uses)),
                        ("discount", &super::money_tr(tr, &site, st.discount_total)),
                        ("revenue", &super::money_tr(tr, &site, st.revenue)),
                    ],
                ),
            )
        }
        None => (String::new(), String::new()),
    };
    let is_new = promo.is_none();
    let page = FormPage {
        csrf: cx.csrf.clone(),
        tr,
        heading: if is_new {
            tr.t("panel.promos.new")
        } else {
            tr.tf1(
                "panel.promos.edit_heading",
                "name",
                promo.map(|p| p.name.as_str()).unwrap_or(""),
            )
        },
        submit_label: if is_new {
            tr.t("panel.promos.submit_new")
        } else {
            tr.t("panel.promos.submit_edit")
        },
        action: match promo {
            Some(p) => format!("/panel/s/{}/promos/{}", site.slug, p.id),
            None => format!("/panel/s/{}/promos/new", site.slug),
        },
        is_new,
        promo_id: promo.map(|p| p.id.clone()).unwrap_or_default(),
        nav: cx.nav,
        form,
        kinds: vec![
            opt("auto", &tr.t("panel.promos.kind.auto")),
            opt("code", &tr.t("panel.promos.kind.code")),
        ],
        types: vec![
            opt("percent", &tr.t("panel.promos.f.type_percent")),
            opt("fixed", &tr.t("panel.promos.f.type_fixed")),
            opt("fixed_price", &tr.t("panel.promos.f.type_fixed_price")),
        ],
        statuses: vec![
            opt("active", &tr.t("common.status.active")),
            opt("paused", &tr.t("common.status.paused")),
            opt("archived", &tr.t("common.status.archived")),
        ],
        start_hint: tr.tf1("panel.promos.f.start_hint", "tz", &site.timezone),
        products_hint,
        slots_html,
        uses_text,
        errors,
    };
    Ok(render(page)?.into_response())
}

pub async fn new_page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "promos", &q).await?;
    let errors = Errors::new(cx.tr);
    form_page(&state, cx, None, PromoForm::blank(), errors).await
}

pub async fn create(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<PromoPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "promos", &Q::default()).await?;
    let form = p.form();
    let mut errors = Errors::new(cx.tr);
    if let Some(v) = parse_form(cx.tr, cx.site(), &form, &mut errors) {
        let input = NewPromo {
            name: v.name,
            kind: v.kind,
            discount_type: v.discount_type,
            value: v.value,
            max_discount: v.max_discount,
            min_subtotal: Some(v.min_subtotal),
            starts_at: v.starts_at.map(time::to_rfc3339),
            ends_at: v.ends_at.map(time::to_rfc3339),
            slots_total: v.slots_total,
            per_customer_limit: v.per_customer_limit,
            product_skus: Some(v.skus),
            stackable: Some(v.stackable),
            priority: Some(v.priority),
            code: opt_str(&form.code),
        };
        match promos::create(&state.db, &state.cfg, &cx.ctx, input).await {
            Ok(_) => {
                return Ok(done(
                    &format!("/panel/s/{}/promos", cx.site().slug),
                    "created",
                ));
            }
            Err(e) => errors.absorb(e, "name")?,
        }
    }
    invalid(&state, cx, None, form, errors).await
}

async fn invalid(
    state: &AppState,
    cx: Cx,
    promo: Option<&Promo>,
    form: PromoForm,
    errors: Errors,
) -> AppResult<Response> {
    let mut res = form_page(state, cx, promo, form, errors).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

pub async fn edit_page(
    State(state): State<AppState>,
    user: SessionUser,
    Path((slug, id)): Path<(String, String)>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "promos", &q).await?;
    let promo = promos::get(&state.db, &cx.ctx, &id).await?;
    let form = PromoForm::from_promo(cx.tr, cx.site(), &promo);
    let errors = Errors::new(cx.tr);
    form_page(&state, cx, Some(&promo), form, errors).await
}

pub async fn update(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<PromoPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "promos", &Q::default()).await?;
    let promo = promos::get(&state.db, &cx.ctx, &id).await?;
    let form = p.form();
    let mut errors = Errors::new(cx.tr);
    if let Some(v) = parse_form(cx.tr, cx.site(), &form, &mut errors) {
        let status = match form.status.as_str() {
            "paused" => PromoStatus::Paused,
            "archived" => PromoStatus::Archived,
            _ => PromoStatus::Active,
        };
        let patch = PromoPatch {
            name: Some(v.name),
            kind: Some(v.kind),
            discount_type: Some(v.discount_type),
            value: Some(v.value),
            max_discount: Some(v.max_discount),
            min_subtotal: Some(v.min_subtotal),
            starts_at: Some(v.starts_at.map(time::to_rfc3339)),
            ends_at: Some(v.ends_at.map(time::to_rfc3339)),
            slots_total: Some(v.slots_total),
            per_customer_limit: Some(v.per_customer_limit),
            product_skus: Some(v.skus),
            stackable: Some(v.stackable),
            priority: Some(v.priority),
            status: Some(status),
        };
        match promos::update(&state.db, &state.cfg, &cx.ctx, &id, patch).await {
            Ok(_) => {
                return Ok(done(
                    &format!("/panel/s/{}/promos/{id}", cx.site().slug),
                    "saved",
                ));
            }
            Err(e) => errors.absorb(e, "name")?,
        }
    }
    invalid(&state, cx, Some(&promo), form, errors).await
}

/// htmx fragment: live slot counter.
pub async fn slots(
    State(state): State<AppState>,
    user: SessionUser,
    Path((slug, id)): Path<(String, String)>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "promos", &Q::default()).await?;
    let s = promos::slots(&state.db, &cx.ctx, &id).await?;
    Ok(Html(slots_fragment(cx.tr, &s)?).into_response())
}
