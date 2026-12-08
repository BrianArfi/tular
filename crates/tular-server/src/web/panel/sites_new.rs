//! `/panel/sites/new`: a site by hand, for people who skip the agent.
use super::{Errors, Nav, csrf, nav_for, opt_str};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use tular_core::{Tr, sites};

#[derive(Default, Clone)]
pub struct SiteForm {
    pub site_name: String,
    pub site_url: String,
}

#[derive(Template)]
#[template(path = "panel/site_new.html")]
struct SiteNewPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    form: SiteForm,
    errors: Errors,
}

pub async fn new_site_page(
    State(state): State<AppState>,
    user: SessionUser,
) -> AppResult<Response> {
    let nav = nav_for(&state, &user, None, "sites").await?;
    let tr = Tr::new(user.account.locale);
    Ok(render(SiteNewPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        form: SiteForm::default(),
        errors: Errors::new(tr),
    })?
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct SitePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    site_name: String,
    #[serde(default)]
    site_url: String,
}

pub async fn new_site_submit(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<SitePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let form = SiteForm {
        site_name: p.site_name.trim().to_string(),
        site_url: p.site_url.trim().to_string(),
    };
    let tr = Tr::new(user.account.locale);
    let mut errors = Errors::new(tr);
    if form.site_name.is_empty() {
        errors.add("site_name", &tr.t("panel.sites.name_required"));
    }
    if opt_str(&form.site_url).is_none() {
        errors.add("site_url", &tr.t("panel.sites.url_required"));
    }
    if !errors.any() {
        let new = sites::NewSite {
            name: form.site_name.clone(),
            url: form.site_url.clone(),
            ..Default::default()
        };
        match sites::create(&state.db, &state.cfg, &user.account, new).await {
            Ok(site) => return Ok(Redirect::to(&format!("/panel/s/{}", site.slug)).into_response()),
            Err(e) => {
                errors.absorb(e, "site_url")?;
                errors.rename("url", "site_url");
                errors.rename("name", "site_name");
            }
        }
    }
    let nav = nav_for(&state, &user, None, "sites").await?;
    let mut res = render(SiteNewPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        form,
        errors,
    })?
    .into_response();
    *res.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}
