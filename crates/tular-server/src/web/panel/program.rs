//! `/panel/s/{slug}/program`: referral program settings.
use super::{
    Cx, Errors, Nav, Opt, Q, csrf, done, money_input, opt, opt_str, parse_money, parse_opt_i64,
    parse_percent, percent_input,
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
use tular_core::{Site, Tr};
use tular_referral::{
    Attribution, LinkMode, Program, ProgramInput, ProgramStatus, RateType, program,
};

#[derive(Default, Clone)]
pub struct ProgramForm {
    pub status: String,
    pub l1_type: String,
    pub l1_value: String,
    pub l2_type: String,
    pub l2_value: String,
    pub buyer_discount_type: String,
    pub buyer_discount_value: String,
    pub buyer_discount_max: String,
    pub buyer_discount_stackable: bool,
    pub hold_days: String,
    pub cookie_days: String,
    pub attribution: String,
    pub min_payout: String,
    pub auto_enroll_buyers: bool,
    pub open_signup: bool,
    pub signup_requires_approval: bool,
    pub landing_url: String,
    pub link_mode: String,
}

fn rate_str(t: RateType) -> &'static str {
    match t {
        RateType::Percent => "percent",
        RateType::Fixed => "fixed",
    }
}

fn rate_value(tr: Tr, site: &Site, t: RateType, v: i64) -> String {
    match t {
        RateType::Percent => percent_input(tr, v),
        RateType::Fixed => money_input(tr, site, v),
    }
}

impl ProgramForm {
    /// Defaults from contract section 3 when no program exists yet.
    fn defaults() -> Self {
        Self {
            status: "active".into(),
            l1_type: "percent".into(),
            l1_value: "20".into(),
            l2_type: "percent".into(),
            l2_value: "5".into(),
            buyer_discount_type: "percent".into(),
            buyer_discount_value: "10".into(),
            buyer_discount_stackable: true,
            hold_days: "14".into(),
            cookie_days: "30".into(),
            attribution: "last_click".into(),
            link_mode: "auto".into(),
            min_payout: "50000".into(),
            auto_enroll_buyers: true,
            open_signup: true,
            ..Default::default()
        }
    }

    fn from_program(tr: Tr, site: &Site, p: &Program) -> Self {
        Self {
            status: match p.status {
                ProgramStatus::Active => "active",
                ProgramStatus::Paused => "paused",
            }
            .into(),
            l1_type: rate_str(p.l1_type).into(),
            l1_value: rate_value(tr, site, p.l1_type, p.l1_value),
            l2_type: rate_str(p.l2_type).into(),
            l2_value: rate_value(tr, site, p.l2_type, p.l2_value),
            buyer_discount_type: rate_str(p.buyer_discount_type).into(),
            buyer_discount_value: rate_value(
                tr,
                site,
                p.buyer_discount_type,
                p.buyer_discount_value,
            ),
            buyer_discount_max: p
                .buyer_discount_max
                .map(|v| money_input(tr, site, v))
                .unwrap_or_default(),
            buyer_discount_stackable: p.buyer_discount_stackable,
            hold_days: p.hold_days.to_string(),
            cookie_days: p.cookie_days.to_string(),
            attribution: match p.attribution {
                Attribution::LastClick => "last_click",
                Attribution::FirstClick => "first_click",
            }
            .into(),
            min_payout: money_input(tr, site, p.min_payout),
            auto_enroll_buyers: p.auto_enroll_buyers,
            open_signup: p.open_signup,
            signup_requires_approval: p.signup_requires_approval,
            landing_url: p.landing_url.clone().unwrap_or_default(),
            link_mode: match p.link_mode {
                LinkMode::Auto => "auto",
                LinkMode::Direct => "direct",
                LinkMode::Tular => "tular",
            }
            .into(),
        }
    }
}

#[derive(Template)]
#[template(path = "panel/program.html")]
struct ProgramPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    form: ProgramForm,
    errors: Errors,
    statuses: Vec<Opt>,
    rate_types: Vec<Opt>,
    attributions: Vec<Opt>,
    link_modes: Vec<Opt>,
}

fn page_of(cx: Cx, form: ProgramForm, errors: Errors) -> ProgramPage {
    let tr = cx.tr;
    ProgramPage {
        csrf: cx.csrf,
        nav: cx.nav,
        tr,
        form,
        errors,
        statuses: vec![
            opt("active", &tr.t("common.status.active")),
            opt("paused", &tr.t("common.status.paused")),
        ],
        rate_types: vec![
            opt("percent", &tr.t("panel.program.rate_percent")),
            opt("fixed", &tr.t("panel.program.rate_fixed")),
        ],
        attributions: vec![
            opt("last_click", &tr.t("panel.program.attr.last_click")),
            opt("first_click", &tr.t("panel.program.attr.first_click")),
        ],
        link_modes: vec![
            opt("auto", &tr.t("panel.program.link.auto")),
            opt("direct", &tr.t("panel.program.link.direct")),
            opt("tular", &tr.t("panel.program.link.tular")),
        ],
    }
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "program", &q).await?;
    let form = match program::get(&state.db, &cx.ctx).await? {
        Some(p) => ProgramForm::from_program(cx.tr, cx.site(), &p),
        None => ProgramForm::defaults(),
    };
    let errors = Errors::new(cx.tr);
    Ok(render(page_of(cx, form, errors))?.into_response())
}

#[derive(Deserialize, Default)]
pub struct ProgramPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    l1_type: String,
    #[serde(default)]
    l1_value: String,
    #[serde(default)]
    l2_type: String,
    #[serde(default)]
    l2_value: String,
    #[serde(default)]
    buyer_discount_type: String,
    #[serde(default)]
    buyer_discount_value: String,
    #[serde(default)]
    buyer_discount_max: String,
    buyer_discount_stackable: Option<String>,
    #[serde(default)]
    hold_days: String,
    #[serde(default)]
    cookie_days: String,
    #[serde(default)]
    attribution: String,
    #[serde(default)]
    min_payout: String,
    auto_enroll_buyers: Option<String>,
    open_signup: Option<String>,
    signup_requires_approval: Option<String>,
    #[serde(default)]
    landing_url: String,
    #[serde(default)]
    link_mode: String,
}

fn rate_type(s: &str) -> RateType {
    if s == "fixed" {
        RateType::Fixed
    } else {
        RateType::Percent
    }
}

/// A rate value typed in a form: percent text or money, depending on `t`.
fn rate_in(
    tr: Tr,
    site: &Site,
    t: RateType,
    raw: &str,
    field: &str,
    errors: &mut Errors,
) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        errors.add(field, &tr.t("panel.v.rate_required"));
        return None;
    }
    let v = match t {
        RateType::Percent => parse_percent(raw),
        RateType::Fixed => parse_money(site, raw),
    };
    if v.is_none() {
        errors.add(
            field,
            &tr.t(match t {
                RateType::Percent => "panel.v.percent_0_100",
                RateType::Fixed => "panel.v.amount",
            }),
        );
    }
    v
}

pub async fn save(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<ProgramPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "program", &Q::default()).await?;
    let site = cx.site().clone();
    let tr = cx.tr;
    let form = ProgramForm {
        status: p.status.clone(),
        l1_type: p.l1_type.clone(),
        l1_value: p.l1_value.trim().into(),
        l2_type: p.l2_type.clone(),
        l2_value: p.l2_value.trim().into(),
        buyer_discount_type: p.buyer_discount_type.clone(),
        buyer_discount_value: p.buyer_discount_value.trim().into(),
        buyer_discount_max: p.buyer_discount_max.trim().into(),
        buyer_discount_stackable: p.buyer_discount_stackable.is_some(),
        hold_days: p.hold_days.trim().into(),
        cookie_days: p.cookie_days.trim().into(),
        attribution: p.attribution.clone(),
        min_payout: p.min_payout.trim().into(),
        auto_enroll_buyers: p.auto_enroll_buyers.is_some(),
        open_signup: p.open_signup.is_some(),
        signup_requires_approval: p.signup_requires_approval.is_some(),
        landing_url: p.landing_url.trim().into(),
        link_mode: p.link_mode.clone(),
    };
    let mut errors = Errors::new(tr);
    let (l1t, l2t, bt) = (
        rate_type(&form.l1_type),
        rate_type(&form.l2_type),
        rate_type(&form.buyer_discount_type),
    );
    let l1 = rate_in(tr, &site, l1t, &form.l1_value, "l1_value", &mut errors);
    let l2 = rate_in(tr, &site, l2t, &form.l2_value, "l2_value", &mut errors);
    let bv = rate_in(
        tr,
        &site,
        bt,
        &form.buyer_discount_value,
        "buyer_discount_value",
        &mut errors,
    );
    let bmax = if form.buyer_discount_max.is_empty() {
        None
    } else {
        match parse_money(&site, &form.buyer_discount_max) {
            Some(v) => Some(v),
            None => {
                errors.add("buyer_discount_max", &tr.t("panel.v.amount"));
                None
            }
        }
    };
    let hold = match parse_opt_i64(&form.hold_days) {
        Ok(Some(v)) => Some(v),
        _ => {
            errors.add("hold_days", &tr.t("panel.v.days_zero"));
            None
        }
    };
    let cookie = match parse_opt_i64(&form.cookie_days) {
        Ok(Some(v)) if v > 0 => Some(v),
        _ => {
            errors.add("cookie_days", &tr.t("panel.v.days_one"));
            None
        }
    };
    let min_payout = match parse_money(&site, &form.min_payout) {
        Some(v) => Some(v),
        None => {
            errors.add("min_payout", &tr.t("panel.v.amount"));
            None
        }
    };
    if !errors.any() {
        let input = ProgramInput {
            status: Some(if form.status == "paused" {
                ProgramStatus::Paused
            } else {
                ProgramStatus::Active
            }),
            l1_type: Some(l1t),
            l1_value: l1,
            l2_type: Some(l2t),
            l2_value: l2,
            buyer_discount_type: Some(bt),
            buyer_discount_value: bv,
            buyer_discount_max: Some(if bt == RateType::Percent { bmax } else { None }),
            buyer_discount_stackable: Some(form.buyer_discount_stackable),
            hold_days: hold,
            cookie_days: cookie,
            attribution: Some(if form.attribution == "first_click" {
                Attribution::FirstClick
            } else {
                Attribution::LastClick
            }),
            min_payout,
            auto_enroll_buyers: Some(form.auto_enroll_buyers),
            open_signup: Some(form.open_signup),
            signup_requires_approval: Some(form.signup_requires_approval),
            landing_url: Some(opt_str(&form.landing_url)),
            // A form without the field (old tab) keeps the stored mode.
            link_mode: match form.link_mode.as_str() {
                "auto" => Some(LinkMode::Auto),
                "direct" => Some(LinkMode::Direct),
                "tular" => Some(LinkMode::Tular),
                _ => None,
            },
        };
        match program::upsert(&state.db, &cx.ctx, input).await {
            Ok(_) => {
                return Ok(done(&format!("/panel/s/{}/program", site.slug), "saved"));
            }
            Err(e) => errors.absorb(e, "l1_value")?,
        }
    }
    let mut res = render(page_of(cx, form, errors))?.into_response();
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}
