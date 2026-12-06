//! `/panel/s/{slug}/settings`: site settings and products.
use super::{Cx, Errors, Nav, Q, csrf, done, failed, parse_money};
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
use tular_core::{
    accounts, limits,
    products::{self, ProductInput},
    sites::{self, SitePatch},
};

#[derive(Default, Clone)]
pub struct SiteForm {
    pub name: String,
    pub url: String,
    pub timezone: String,
    pub allowed_origins: String,
    pub branding: bool,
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

#[derive(Template)]
#[template(path = "panel/settings.html")]
struct SettingsPage {
    csrf: Option<String>,
    nav: Nav,
    form: SiteForm,
    errors: Errors,
    can_unbrand: bool,
    currency: String,
    products: Vec<ProductRow>,
    pform: ProductForm,
    product_errors: Errors,
}

async fn build(
    state: &AppState,
    cx: Cx,
    form: Option<SiteForm>,
    errors: Errors,
    pform: ProductForm,
    product_errors: Errors,
) -> AppResult<Response> {
    let site = cx.site().clone();
    let plan = accounts::effective_plan(&cx.ctx.account, &state.cfg);
    let list = products::list(&state.db, &cx.ctx).await?;
    let form = form.unwrap_or_else(|| SiteForm {
        name: site.name.clone(),
        url: site.url.clone(),
        timezone: site.timezone.clone(),
        allowed_origins: site.allowed_origins.join("\n"),
        branding: site.branding,
    });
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

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "settings", &q).await?;
    build(
        &state,
        cx,
        None,
        Errors::default(),
        blank_product(),
        Errors::default(),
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
}

pub async fn save(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<SitePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let plan = accounts::effective_plan(&cx.ctx.account, &state.cfg);
    let can_unbrand = limits::for_plan(plan).remove_branding;
    let form = SiteForm {
        name: p.name.trim().into(),
        url: p.url.trim().into(),
        timezone: p.timezone.trim().into(),
        allowed_origins: p.allowed_origins.clone(),
        branding: p.branding.is_some() || !can_unbrand,
    };
    let mut errors = Errors::default();
    if form.name.is_empty() {
        errors.add("name", "Nama situs wajib diisi.");
    }
    if form.url.is_empty() {
        errors.add("url", "Alamat situs wajib diisi.");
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
    let cx = Cx::open(&state, &user, &slug, "settings", &Q::default()).await?;
    let pform = ProductForm {
        sku: p.sku.trim().into(),
        name: p.product_name.trim().into(),
        price: p.price.trim().into(),
        active: p.active.is_some(),
    };
    let mut errors = Errors::default();
    if pform.sku.is_empty() {
        errors.add("sku", "SKU wajib diisi.");
    }
    if pform.name.is_empty() {
        errors.add("product_name", "Nama produk wajib diisi.");
    }
    let price = parse_money(cx.site(), &pform.price);
    if price.is_none() {
        errors.add("price", "Tulis harga pakai angka, contoh 499000.");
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
    let mut res = build(&state, cx, None, Errors::default(), pform, errors).await?;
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
