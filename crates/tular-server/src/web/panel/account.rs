//! `/panel/account`: plan and usage, upgrade CTA, profile, export, delete.
use super::{Errors, Nav, csrf, done, fmt_int, nav_for, url_enc};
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
use tular_core::{Plan, accounts, audit, limits, sites, time};

pub struct UsageRow {
    pub label: &'static str,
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
}

#[derive(Template)]
#[template(path = "panel/account.html")]
struct AccountPage {
    csrf: Option<String>,
    nav: Nav,
    plan_label: &'static str,
    plan_tone: &'static str,
    plan_note: String,
    usage: Vec<UsageRow>,
    can_upgrade: bool,
    upgrade_pro: String,
    upgrade_business: String,
    form: ProfileForm,
    errors: Errors,
    delete_error: String,
}

fn plan_view(p: Plan) -> (&'static str, &'static str) {
    match p {
        Plan::Free => ("Free", "slate"),
        Plan::Pro => ("Pro", "green"),
        Plan::Business => ("Business", "blue"),
        Plan::Selfhost => ("Self-host", "amber"),
    }
}

fn usage_row(label: &'static str, used: i64, max: Option<i64>) -> UsageRow {
    match max {
        Some(m) => UsageRow {
            label,
            text: format!("{} dari {}", fmt_int(used), fmt_int(m)),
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
            text: format!("{} (tanpa batas)", fmt_int(used)),
            limited: false,
            w: 0,
            tone: "",
        },
    }
}

fn upgrade_link(wa: &str, email: &str, plan: &str) -> String {
    if wa.is_empty() {
        return String::new();
    }
    let text = format!(
        "Halo, gw mau upgrade Tular ke paket {plan}. Email akun gw: {email}. Tolong kirim cara bayarnya."
    );
    format!("https://wa.me/{wa}?text={}", url_enc(&text))
}

async fn build(
    state: &AppState,
    user: &SessionUser,
    q: &super::Q,
    form: ProfileForm,
    errors: Errors,
    delete_error: String,
) -> AppResult<Response> {
    let mut nav = nav_for(state, user, None, "account").await?;
    nav.flash = super::flash_msg(q);
    let plan = accounts::effective_plan(&user.account, &state.cfg);
    let lim = limits::for_plan(plan);
    let u = limits::usage(&state.db, &user.account).await?;
    let (plan_label, plan_tone) = plan_view(plan);
    let plan_note = match plan {
        Plan::Free => "Gratis selamanya buat mulai. Naik paket kalau butuh lebih banyak situs, order, dan fitur.".to_string(),
        Plan::Pro => "Paket Pro: kode massal, ekspor CSV, dan branding bisa dimatikan.".to_string(),
        Plan::Business => "Paket Business: batas terbesar dan semua fitur.".to_string(),
        Plan::Selfhost => "Server ini self-host, jadi gak ada batas paket.".to_string(),
    };
    let usage = vec![
        usage_row("Situs", u.sites, lim.sites),
        usage_row("Promo aktif", u.active_promos, lim.active_promos),
        usage_row(
            "Order bulan ini",
            u.conversions_this_month,
            lim.conversions_per_month,
        ),
        usage_row("Email bulan ini", u.emails_this_month, lim.emails_per_month),
    ];
    let can_upgrade = matches!(plan, Plan::Free | Plan::Pro);
    let mut res = render(AccountPage {
        csrf: Some(user.csrf.clone()),
        nav,
        plan_label,
        plan_tone,
        plan_note,
        usage,
        can_upgrade,
        upgrade_pro: upgrade_link(&state.cfg.upgrade_wa, &user.account.email, "Pro"),
        upgrade_business: upgrade_link(&state.cfg.upgrade_wa, &user.account.email, "Business"),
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
    let form = ProfileForm {
        name: user.account.name.clone(),
        wa: user.account.wa.clone(),
        consent: user.account.marketing_consent,
    };
    build(&state, &user, &q, form, Errors::default(), String::new()).await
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
        Ok(_) => return Ok(done("/panel/account", "profile")),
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
            ProfileForm {
                name: user.account.name.clone(),
                wa: user.account.wa.clone(),
                consent: user.account.marketing_consent,
            },
            Errors::default(),
            "Emailnya belum sama dengan email akun lo.".into(),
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
