//! `/panel/s/{slug}/conversions`: list, manual entry, refund.
use super::{
    Cx, Errors, Nav, Q, csrf, done_warn, failed, opt_str, parse_local, parse_money, show_rfc,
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
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tular_core::{crypto, time};
use tular_promo::CustomerInput;
use tular_referral::{ConversionInput, ConversionSource, ConversionStatus, conversions};

pub struct Row {
    pub order_id: String,
    pub product: String,
    pub when: String,
    pub buyer: String,
    pub paid: String,
    pub discount: String,
    pub affiliate: String,
    pub code: String,
    pub status_label: &'static str,
    pub status_tone: &'static str,
    pub over_limit: bool,
    pub refundable: bool,
    pub refund_action: String,
}

#[derive(Default, Clone)]
pub struct OrderForm {
    pub order_id: String,
    pub amount_paid: String,
    pub subtotal: String,
    pub product_name: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub code: String,
    pub ref_code: String,
    pub occurred_at: String,
}

#[derive(Template)]
#[template(path = "panel/conversions.html")]
struct ListPage {
    csrf: Option<String>,
    nav: Nav,
    rows: Vec<Row>,
    next: Option<String>,
    form: OrderForm,
    errors: Errors,
}

async fn build(
    state: &AppState,
    cx: Cx,
    q: &Q,
    form: OrderForm,
    errors: Errors,
) -> AppResult<Response> {
    let page = conversions::list(&state.db, &cx.ctx, None, None, 50, q.cursor.as_deref()).await?;
    let site = cx.site().clone();
    let rows = page
        .data
        .iter()
        .map(|c| {
            let completed = c.status == ConversionStatus::Completed;
            Row {
                order_id: c.order_id.clone(),
                product: c.product_name.clone(),
                when: show_rfc(&site, &c.occurred_at),
                buyer: c
                    .customer
                    .as_ref()
                    .map(|u| {
                        [
                            u.name.as_str(),
                            u.email.as_deref().unwrap_or(""),
                            u.phone.as_deref().unwrap_or(""),
                        ]
                        .into_iter()
                        .find(|s| !s.is_empty())
                        .unwrap_or("-")
                        .to_string()
                    })
                    .unwrap_or_else(|| "-".into()),
                paid: super::fmt_money(&site, c.amount_paid),
                discount: if c.discount_total > 0 {
                    super::fmt_money(&site, c.discount_total)
                } else {
                    String::new()
                },
                affiliate: c.affiliate_code.clone().unwrap_or_default(),
                code: c.code.clone().unwrap_or_default(),
                status_label: if completed { "Selesai" } else { "Di-refund" },
                status_tone: if completed { "green" } else { "slate" },
                over_limit: c.over_limit,
                refundable: completed,
                refund_action: format!("/panel/s/{}/conversions/{}/refund", site.slug, c.id),
            }
        })
        .collect();
    Ok(render(ListPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        rows,
        next: page.next_cursor,
        form,
        errors,
    })?
    .into_response())
}

pub async fn list(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "conversions", &q).await?;
    build(&state, cx, &q, OrderForm::default(), Errors::default()).await
}

#[derive(Deserialize, Default)]
pub struct OrderPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    order_id: String,
    #[serde(default)]
    amount_paid: String,
    #[serde(default)]
    subtotal: String,
    #[serde(default)]
    product_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default)]
    code: String,
    #[serde(default, rename = "ref")]
    ref_code: String,
    #[serde(default)]
    occurred_at: String,
}

pub async fn create(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<OrderPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "conversions", &Q::default()).await?;
    let site = cx.site().clone();
    let form = OrderForm {
        order_id: p.order_id.trim().into(),
        amount_paid: p.amount_paid.trim().into(),
        subtotal: p.subtotal.trim().into(),
        product_name: p.product_name.trim().into(),
        name: p.name.trim().into(),
        email: p.email.trim().into(),
        phone: p.phone.trim().into(),
        code: p.code.trim().into(),
        ref_code: p.ref_code.trim().into(),
        occurred_at: p.occurred_at.trim().into(),
    };
    let mut errors = Errors::default();
    let amount = match parse_money(&site, &form.amount_paid) {
        Some(v) => Some(v),
        None => {
            errors.add("amount_paid", "Tulis jumlah pakai angka, contoh 179100.");
            None
        }
    };
    let subtotal = if form.subtotal.is_empty() {
        None
    } else {
        match parse_money(&site, &form.subtotal) {
            Some(v) => Some(v),
            None => {
                errors.add("subtotal", "Tulis nominal pakai angka saja.");
                None
            }
        }
    };
    let occurred = match parse_local(&site, &form.occurred_at) {
        Ok(v) => v,
        Err(()) => {
            errors.add("occurred_at", "Format tanggal belum benar.");
            None
        }
    };
    if let (Some(amount), false) = (amount, errors.any()) {
        let order_id = if form.order_id.is_empty() {
            format!("manual-{}", crypto::random_code(8).to_lowercase())
        } else {
            form.order_id.clone()
        };
        let customer = if form.email.is_empty() && form.phone.is_empty() && form.name.is_empty() {
            None
        } else {
            Some(CustomerInput {
                email: opt_str(&form.email),
                phone: opt_str(&form.phone),
                name: opt_str(&form.name),
            })
        };
        let input = ConversionInput {
            order_id,
            quote_id: None,
            amount_paid: amount,
            currency: None,
            customer,
            code: opt_str(&form.code),
            r#ref: opt_str(&form.ref_code),
            product_name: opt_str(&form.product_name),
            subtotal,
            occurred_at: occurred.map(time::to_rfc3339),
            metadata: None,
        };
        match conversions::record(
            &state.db,
            &state.cfg,
            &state.secrets,
            &cx.ctx,
            input,
            ConversionSource::Manual,
        )
        .await
        {
            Ok(r) => {
                let back = format!("/panel/s/{}/conversions", site.slug);
                let code = if r.created { "order" } else { "order_replay" };
                return Ok(done_warn(&back, code, &r.warnings));
            }
            Err(e) => errors.absorb(e, "order_id")?,
        }
    }
    let mut res = build(&state, cx, &Q::default(), form, errors).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn refund(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "conversions", &Q::default()).await?;
    let back = format!("/panel/s/{}/conversions", cx.site().slug);
    match conversions::refund(&state.db, &cx.ctx, &id).await {
        Ok(_) => Ok(super::done(&back, "refunded")),
        Err(e) => failed(&back, e),
    }
}
