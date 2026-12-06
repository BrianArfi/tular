//! `/onboarding` and `/panel/sites/new`.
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
use tular_core::{Tr, accounts, sites};

#[derive(Default, Clone)]
pub struct OnboardingForm {
    pub name: String,
    pub wa: String,
    pub consent: bool,
    pub site_name: String,
    pub site_url: String,
}

#[derive(Template)]
#[template(path = "onboarding/onboarding.html")]
struct OnboardingPage {
    csrf: Option<String>,
    tr: Tr,
    form: OnboardingForm,
    errors: Errors,
}

#[derive(Deserialize, Default)]
pub struct OnboardingPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    wa: String,
    consent: Option<String>,
    #[serde(default)]
    site_name: String,
    #[serde(default)]
    site_url: String,
}

pub async fn page(State(state): State<AppState>, user: SessionUser) -> AppResult<Response> {
    if user.account.onboarded && !sites::list(&state.db, &user.account.id).await?.is_empty() {
        return Ok(Redirect::to("/panel").into_response());
    }
    let form = OnboardingForm {
        name: user.account.name.clone(),
        wa: user.account.wa.clone(),
        consent: user.account.marketing_consent,
        ..Default::default()
    };
    let tr = Tr::new(user.account.locale);
    Ok(render(OnboardingPage {
        csrf: Some(user.csrf.clone()),
        tr,
        form,
        errors: Errors::new(tr),
    })?
    .into_response())
}

pub async fn submit(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<OnboardingPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let form = OnboardingForm {
        name: p.name.trim().to_string(),
        wa: p.wa.trim().to_string(),
        consent: p.consent.is_some(),
        site_name: p.site_name.trim().to_string(),
        site_url: p.site_url.trim().to_string(),
    };
    let tr = Tr::new(user.account.locale);
    let mut errors = Errors::new(tr);
    if form.name.is_empty() {
        errors.add("name", &tr.t("panel.v.name_required_plain"));
    }
    let has_site = !sites::list(&state.db, &user.account.id).await?.is_empty();
    if !has_site {
        if form.site_name.is_empty() {
            errors.add("site_name", &tr.t("panel.sites.name_required"));
        }
        if form.site_url.is_empty() {
            errors.add("site_url", &tr.t("panel.sites.url_required"));
        }
    }
    if !errors.any() {
        match accounts::update_profile(
            &state.db,
            &user.account.id,
            &form.name,
            &form.wa,
            form.consent,
        )
        .await
        {
            Ok(account) => {
                if has_site {
                    return Ok(Redirect::to("/panel").into_response());
                }
                let new = sites::NewSite {
                    name: form.site_name.clone(),
                    url: form.site_url.clone(),
                    ..Default::default()
                };
                match sites::create(&state.db, &state.cfg, &account, new).await {
                    Ok(site) => {
                        return Ok(Redirect::to(&format!("/panel/s/{}", site.slug)).into_response());
                    }
                    Err(e) => {
                        errors.absorb(e, "site_url")?;
                        errors.rename("url", "site_url");
                        errors.rename("name", "site_name");
                    }
                }
            }
            Err(e) => errors.absorb(e, "wa")?,
        }
    }
    let mut res = render(OnboardingPage {
        csrf: Some(user.csrf.clone()),
        tr,
        form,
        errors,
    })?
    .into_response();
    *res.status_mut() = axum::http::StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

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
    if !user.account.onboarded {
        return Ok(Redirect::to("/onboarding").into_response());
    }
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
