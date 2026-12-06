//! `/panel/account`: plan and usage, upgrade CTA, profile, export, delete.
use super::{Errors, Nav, Opt, csrf, done, nav_for, opt};
use crate::{
    app::AppState,
    error::AppResult,
    web::{
        auth::{COOKIE, SessionUser},
        render,
    },
};
use askama::Template;
use axum::{
    Form,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use tular_core::{Locale, Plan, Tr, accounts, audit, limits, pricing, sites, time};

pub struct UsageRow {
    pub label: String,
    pub text: String,
    pub limited: bool,
    pub w: i64,
    pub tone: &'static str,
}

#[derive(Default, Clone)]
pub struct ProfileForm {
    pub name: String,
    pub wa: String,
    pub consent: bool,
    pub locale: String,
}

/// A plan other than the current one, with its price and upgrade button.
pub struct PlanCard {
    pub name: String,
    pub price: String,
    pub features: Vec<String>,
    pub cta_url: String,
    pub cta_label: String,
}

#[derive(Template)]
#[template(path = "panel/account.html")]
struct AccountPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    plan_label: String,
    plan_tone: &'static str,
    plan_note: String,
    plan_price: String,
    plan_features: Vec<String>,
    usage: Vec<UsageRow>,
    other_plans: Vec<PlanCard>,
    upgrade_hint: String,
    no_contact: bool,
    lang_options: Vec<Opt>,
    form: ProfileForm,
    errors: Errors,
    delete_error: String,
}

fn plan_tone(p: Plan) -> &'static str {
    match p {
        Plan::Free => "slate",
        Plan::Pro => "green",
        Plan::Business => "blue",
        Plan::Selfhost => "amber",
    }
}

fn usage_row(tr: Tr, label: &str, used: i64, max: Option<i64>) -> UsageRow {
    let label = tr.t(label);
    match max {
        Some(m) => UsageRow {
            label,
            text: tr.tf("common.of", &[("a", &tr.int(used)), ("b", &tr.int(m))]),
            limited: true,
            w: (used.min(m) * 300 / m.max(1)).clamp(0, 300),
            tone: if used >= m {
                "full"
            } else if used * 5 >= m * 4 {
                "warn"
            } else {
                ""
            },
        },
        None => UsageRow {
            label,
            text: tr.tf1("account.usage.unlimited", "n", &tr.int(used)),
            limited: false,
            w: 0,
            tone: "",
        },
    }
}

async fn build(
    state: &AppState,
    user: &SessionUser,
    q: &super::Q,
    form: ProfileForm,
    errors: Errors,
    delete_error: String,
) -> AppResult<Response> {
    let tr = Tr::new(user.account.locale);
    let locale = tr.locale();
    let mut nav = nav_for(state, user, None, "account").await?;
    nav.flash = super::flash_msg(q);
    let plan = accounts::effective_plan(&user.account, &state.cfg);
    let lim = limits::for_plan(plan);
    let u = limits::usage(&state.db, &user.account).await?;
    let plan_note = tr.t(match plan {
        Plan::Free => "account.plan.note_free",
        Plan::Pro => "account.plan.note_pro",
        Plan::Business => "account.plan.note_business",
        Plan::Selfhost => "account.plan.note_selfhost",
    });
    let usage = vec![
        usage_row(tr, "account.usage.sites", u.sites, lim.sites),
        usage_row(
            tr,
            "account.usage.promos",
            u.active_promos,
            lim.active_promos,
        ),
        usage_row(
            tr,
            "account.usage.conversions",
            u.conversions_this_month,
            lim.conversions_per_month,
        ),
        usage_row(
            tr,
            "account.usage.emails",
            u.emails_this_month,
            lim.emails_per_month,
        ),
    ];
    let upgrade_to: &[Plan] = match plan {
        Plan::Free => &[Plan::Pro, Plan::Business],
        Plan::Pro => &[Plan::Business],
        _ => &[],
    };
    let mut other_plans = Vec::new();
    let mut any_link = false;
    let mut mailto = false;
    for p in upgrade_to {
        let url = pricing::upgrade_url(
            locale,
            &state.cfg.upgrade_wa,
            &state.cfg.upgrade_email,
            &user.account.email,
            *p,
        );
        any_link |= !url.is_empty();
        mailto |= url.starts_with("mailto:");
        let name = pricing::plan_name(locale, *p);
        other_plans.push(PlanCard {
            name: name.to_string(),
            price: pricing::price_per_month(locale, *p),
            features: pricing::feature_lines(&tr, *p),
            cta_label: tr.tf1(
                if url.starts_with("mailto:") {
                    "account.upgrade.cta_email"
                } else {
                    "account.upgrade.cta_wa"
                },
                "plan",
                name,
            ),
            cta_url: url,
        });
    }
    let upgrade_hint = if !any_link {
        String::new()
    } else if mailto {
        tr.t("account.upgrade.hint_email")
    } else {
        tr.t("account.upgrade.hint_wa")
    };
    let mut res = render(AccountPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        plan_label: pricing::plan_name(locale, plan).to_string(),
        plan_tone: plan_tone(plan),
        plan_note,
        plan_price: pricing::price_per_month(locale, plan),
        plan_features: pricing::feature_lines(&tr, plan),
        usage,
        no_contact: !upgrade_to.is_empty() && !any_link,
        other_plans,
        upgrade_hint,
        lang_options: Locale::ALL
            .iter()
            .map(|l| opt(l.as_str(), l.label()))
            .collect(),
        form,
        errors,
        delete_error,
    })?
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Query(q): Query<super::Q>,
) -> AppResult<Response> {
    let form = profile_form(&user);
    build(&state, &user, &q, form, Errors::default(), String::new()).await
}

fn profile_form(user: &SessionUser) -> ProfileForm {
    ProfileForm {
        name: user.account.name.clone(),
        wa: user.account.wa.clone(),
        consent: user.account.marketing_consent,
        locale: user.account.locale.as_str().to_string(),
    }
}

#[derive(Deserialize, Default)]
pub struct ProfilePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    wa: String,
    consent: Option<String>,
    #[serde(default)]
    locale: String,
}

pub async fn profile(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<ProfilePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let form = ProfileForm {
        name: p.name.trim().into(),
        wa: p.wa.trim().into(),
        consent: p.consent.is_some(),
        locale: p.locale.trim().to_string(),
    };
    let mut errors = Errors::default();
    match accounts::update_profile(
        &state.db,
        &user.account.id,
        &form.name,
        &form.wa,
        form.consent,
    )
    .await
    {
        Ok(_) => {
            if let Some(l) = Locale::parse(&form.locale) {
                accounts::set_locale(&state.db, &user.account.id, l).await?;
            }
            return Ok(done("/panel/account", "profile"));
        }
        Err(e) => errors.absorb(e, "wa")?,
    }
    let mut res = build(
        &state,
        &user,
        &super::Q::default(),
        form,
        errors,
        String::new(),
    )
    .await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

pub async fn export(State(state): State<AppState>, user: SessionUser) -> AppResult<Response> {
    let v = accounts::export_json(&state.db, &user.account.id).await?;
    let body =
        serde_json::to_string_pretty(&v).map_err(|e| tular_core::Error::Internal(e.into()))?;
    let mut res = (StatusCode::OK, body).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"tular-export.json\""),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct DeletePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    confirm_email: String,
}

pub async fn delete(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<DeletePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    if !p
        .confirm_email
        .trim()
        .eq_ignore_ascii_case(&user.account.email)
    {
        let mut res = build(
            &state,
            &user,
            &super::Q::default(),
            profile_form(&user),
            Errors::default(),
            Tr::new(user.account.locale).t("account.delete.mismatch"),
        )
        .await?;
        *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
        return Ok(res);
    }
    // Keep a trace without personal data: the account id only.
    let _ = audit::log(
        &state.db,
        None,
        None,
        &tular_core::Actor::User(user.account.id.clone()),
        "account.delete",
        Some(&user.account.id),
        serde_json::json!({ "at": time::now(), "sites": sites::list(&state.db, &user.account.id).await.map(|s| s.len()).unwrap_or(0) }),
    )
    .await;
    accounts::delete(&state.db, &user.account.id).await?;
    let mut res = Redirect::to("/").into_response();
    let secure = if state.cfg.is_https() { "; Secure" } else { "" };
    if let Ok(v) = HeaderValue::from_str(&format!(
        "{COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{secure}"
    )) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
    Ok(res)
}
