//! `/panel/s/{slug}/affiliates`: list, add, detail, update, new portal link.
use super::{
    Cx, Errors, Nav, Opt, Q, csrf, money_input, opt, opt_str, parse_money, parse_percent,
    percent_input, show_rfc_tr, status,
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
    Affiliate, AffiliatePatch, AffiliateSource, AffiliateStatus, NewAffiliate, RateType,
    affiliates, program,
};

pub struct Row {
    pub id: String,
    pub name: String,
    pub contact: String,
    pub code: String,
    pub status_label: String,
    pub status_tone: &'static str,
    pub source: String,
    pub joined: String,
}

pub struct Created {
    pub name: String,
    pub portal_url: String,
    pub code: String,
    pub link: String,
}

#[derive(Default, Clone)]
pub struct AddForm {
    pub name: String,
    pub email: String,
    pub phone: String,
    pub code: String,
    pub parent_code: String,
}

#[derive(Template)]
#[template(path = "panel/affiliates.html")]
struct ListPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    rows: Vec<Row>,
    next: Option<String>,
    search: String,
    created: Option<Created>,
    form: AddForm,
    errors: Errors,
}

fn status_view(tr: Tr, s: AffiliateStatus) -> (String, &'static str) {
    status::affiliate(tr, s)
}

fn source_text(tr: Tr, s: AffiliateSource) -> String {
    tr.t(match s {
        AffiliateSource::Manual => "panel.affiliates.source.manual",
        AffiliateSource::Buyer => "panel.affiliates.source.buyer",
        AffiliateSource::Signup => "panel.affiliates.source.signup",
        AffiliateSource::Api => "panel.affiliates.source.api",
    })
}

async fn build_list(
    state: &AppState,
    cx: Cx,
    q: &Q,
    created: Option<Created>,
    form: AddForm,
    errors: Errors,
) -> AppResult<Response> {
    let search = q.q.clone().unwrap_or_default();
    let page = affiliates::list(
        &state.db,
        &cx.ctx,
        None,
        Some(&search),
        50,
        q.cursor.as_deref(),
    )
    .await?;
    let site = cx.site().clone();
    let tr = cx.tr;
    let rows = page
        .data
        .iter()
        .map(|a| {
            let (status_label, status_tone) = status_view(tr, a.status);
            Row {
                id: a.id.clone(),
                name: a.name.clone(),
                contact: a
                    .email
                    .clone()
                    .or_else(|| a.phone.clone())
                    .unwrap_or_default(),
                code: a.code.clone(),
                status_label,
                status_tone,
                source: source_text(tr, a.source),
                joined: show_rfc_tr(tr, &site, &a.created_at),
            }
        })
        .collect();
    Ok(render(ListPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        rows,
        next: page.next_cursor,
        search,
        created,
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
    let cx = Cx::open(&state, &user, &slug, "affiliates", &q).await?;
    let errors = Errors::new(cx.tr);
    build_list(&state, cx, &q, None, AddForm::default(), errors).await
}

#[derive(Deserialize, Default)]
pub struct AddPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    parent_code: String,
}

pub async fn create(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<AddPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "affiliates", &Q::default()).await?;
    let form = AddForm {
        name: p.name.trim().into(),
        email: p.email.trim().into(),
        phone: p.phone.trim().into(),
        code: p.code.trim().into(),
        parent_code: p.parent_code.trim().into(),
    };
    let tr = cx.tr;
    let mut errors = Errors::new(tr);
    if form.name.is_empty() {
        errors.add("name", &tr.t("panel.v.name_required_plain"));
    }
    if form.email.is_empty() && form.phone.is_empty() {
        errors.add("email", &tr.t("panel.v.contact_required"));
    }
    if !errors.any() {
        let input = NewAffiliate {
            name: form.name.clone(),
            email: opt_str(&form.email),
            phone: opt_str(&form.phone),
            parent_code: opt_str(&form.parent_code),
            code: opt_str(&form.code),
            status: None,
        };
        match affiliates::create(
            &state.db,
            &state.cfg,
            &state.secrets,
            &cx.ctx,
            input,
            AffiliateSource::Manual,
        )
        .await
        {
            Ok(c) => {
                let created = Created {
                    name: c.affiliate.name.clone(),
                    portal_url: c.portal_url,
                    code: c.affiliate.code.clone(),
                    link: c.affiliate.link,
                };
                let mut res = build_list(
                    &state,
                    cx,
                    &Q::default(),
                    Some(created),
                    AddForm::default(),
                    Errors::new(tr),
                )
                .await?;
                res.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                return Ok(res);
            }
            Err(e) => errors.absorb(e, "email")?,
        }
    }
    let mut res = build_list(&state, cx, &Q::default(), None, form, errors).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

// ---------------------------------------------------------------- detail

pub struct Detail {
    pub id: String,
    pub name: String,
    pub code: String,
    pub link: String,
    pub email: String,
    pub phone: String,
    pub parent: String,
    pub source: String,
    pub payout: String,
    pub joined: String,
    pub status_label: String,
    pub status_tone: &'static str,
}

pub struct Tile {
    pub label: String,
    pub value: String,
    pub hint: String,
}

pub struct RefRow {
    pub name: String,
    pub level: i64,
    pub amount: String,
    pub commission: String,
    pub status_label: String,
    pub status_tone: &'static str,
    pub when: String,
}

#[derive(Default, Clone)]
pub struct EditForm {
    pub name: String,
    pub status: String,
    pub l1: String,
    pub l2: String,
}

#[derive(Template)]
#[template(path = "panel/affiliate.html")]
struct DetailPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    a: Detail,
    tiles: Vec<Tile>,
    referrals: Vec<RefRow>,
    form: EditForm,
    errors: Errors,
    statuses: Vec<Opt>,
    l1_hint: String,
    l2_hint: String,
    new_portal: Option<String>,
}

fn status_str(s: AffiliateStatus) -> &'static str {
    match s {
        AffiliateStatus::Active => "active",
        AffiliateStatus::Pending => "pending",
        AffiliateStatus::Blocked => "blocked",
    }
}

fn rate_text(tr: Tr, site: &Site, t: RateType, v: i64) -> String {
    match t {
        RateType::Percent => percent_input(tr, v),
        RateType::Fixed => money_input(tr, site, v),
    }
}

async fn build_detail(
    state: &AppState,
    cx: Cx,
    a: Affiliate,
    form: Option<EditForm>,
    errors: Errors,
    new_portal: Option<String>,
) -> AppResult<Response> {
    let site = cx.site().clone();
    let tr = cx.tr;
    let prog = program::get(&state.db, &cx.ctx).await?;
    let a = affiliates::with_base(&state.cfg, a);
    let st = a.stats.clone().unwrap_or_default();
    let refs = affiliates::referrals(&state.db, &site.id, &a.id, 50).await?;
    let (l1t, l1v, l2t, l2v) = match &prog {
        Some(p) => (p.l1_type, p.l1_value, p.l2_type, p.l2_value),
        None => (RateType::Percent, 0, RateType::Percent, 0),
    };
    let form = form.unwrap_or_else(|| EditForm {
        name: a.name.clone(),
        status: status_str(a.status).into(),
        l1: a
            .l1_value_override
            .map(|v| rate_text(tr, &site, l1t, v))
            .unwrap_or_default(),
        l2: a
            .l2_value_override
            .map(|v| rate_text(tr, &site, l2t, v))
            .unwrap_or_default(),
    });
    let m = |v: i64| super::money_tr(tr, &site, v);
    let tiles = vec![
        Tile {
            label: tr.t("panel.overview.tile.clicks"),
            value: tr.int(st.clicks),
            hint: tr.tf1("panel.overview.hint.unique", "n", &tr.int(st.unique_clicks)),
        },
        Tile {
            label: tr.t("panel.affiliates.tile.tier1"),
            value: tr.int(st.referrals_l1),
            hint: tr.tf1("panel.affiliates.hint.revenue", "amount", &m(st.revenue_l1)),
        },
        Tile {
            label: tr.t("panel.affiliates.tile.tier2"),
            value: tr.int(st.referrals_l2),
            hint: String::new(),
        },
        Tile {
            label: tr.t("panel.overview.tile.pending"),
            value: m(st.pending),
            hint: String::new(),
        },
        Tile {
            label: tr.t("panel.overview.tile.approved"),
            value: m(st.approved),
            hint: tr.tf1(
                "panel.affiliates.hint.available",
                "amount",
                &m(st.available),
            ),
        },
        Tile {
            label: tr.t("panel.affiliates.tile.requested"),
            value: m(st.requested),
            hint: String::new(),
        },
        Tile {
            label: tr.t("panel.affiliates.tile.paid"),
            value: m(st.paid),
            hint: String::new(),
        },
    ];
    let (status_label, status_tone) = status_view(tr, a.status);
    let page = DetailPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        a: Detail {
            id: a.id.clone(),
            name: a.name.clone(),
            code: a.code.clone(),
            link: a.link.clone(),
            email: a.email.clone().unwrap_or_else(|| "-".into()),
            phone: a.phone.clone().unwrap_or_else(|| "-".into()),
            parent: a.parent_name.clone().unwrap_or_else(|| "-".into()),
            source: source_text(tr, a.source),
            payout: tr.t(if a.has_payout_details {
                "panel.affiliates.payout_filled"
            } else {
                "panel.affiliates.payout_missing"
            }),
            joined: show_rfc_tr(tr, &site, &a.created_at),
            status_label,
            status_tone,
        },
        tiles,
        referrals: refs
            .iter()
            .map(|r| RefRow {
                name: r.name_masked.clone(),
                level: r.level,
                amount: m(r.amount_paid),
                commission: m(r.commission),
                status_label: status::referral(tr, &r.status, &r.commission_status).0,
                status_tone: status::referral(tr, &r.status, &r.commission_status).1,
                when: show_rfc_tr(tr, &site, &r.occurred_at),
            })
            .collect(),
        form,
        errors,
        statuses: vec![
            opt("active", &tr.t("panel.status.active")),
            opt("pending", &tr.t("panel.status.pending")),
            opt("blocked", &tr.t("panel.status.blocked")),
        ],
        l1_hint: tr.tf1(
            "panel.affiliates.override_hint",
            "rate",
            &rate_label(tr, &site, l1t, l1v),
        ),
        l2_hint: tr.tf1(
            "panel.affiliates.override_hint",
            "rate",
            &rate_label(tr, &site, l2t, l2v),
        ),
        new_portal,
    };
    Ok(render(page)?.into_response())
}

fn rate_label(tr: Tr, site: &Site, t: RateType, v: i64) -> String {
    match t {
        RateType::Percent => super::pct_label(tr, v),
        RateType::Fixed => super::money_tr(tr, site, v),
    }
}

pub async fn detail(
    State(state): State<AppState>,
    user: SessionUser,
    Path((slug, id)): Path<(String, String)>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "affiliates", &q).await?;
    let a = affiliates::get(&state.db, &cx.ctx, &id).await?;
    let errors = Errors::new(cx.tr);
    build_detail(&state, cx, a, None, errors, None).await
}

#[derive(Deserialize, Default)]
pub struct EditPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    l1_value_override: String,
    #[serde(default)]
    l2_value_override: String,
}

pub async fn update(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<EditPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "affiliates", &Q::default()).await?;
    let current = affiliates::get(&state.db, &cx.ctx, &id).await?;
    let prog = program::get(&state.db, &cx.ctx).await?;
    let site = cx.site().clone();
    let form = EditForm {
        name: p.name.trim().into(),
        status: p.status.clone(),
        l1: p.l1_value_override.trim().into(),
        l2: p.l2_value_override.trim().into(),
    };
    let tr = cx.tr;
    let mut errors = Errors::new(tr);
    if form.name.is_empty() {
        errors.add("name", &tr.t("panel.v.name_required_plain"));
    }
    let (l1t, l2t) = prog
        .as_ref()
        .map(|p| (p.l1_type, p.l2_type))
        .unwrap_or((RateType::Percent, RateType::Percent));
    let parse_ov =
        |raw: &str, t: RateType, field: &str, errors: &mut Errors| -> Option<Option<i64>> {
            if raw.is_empty() {
                return Some(None);
            }
            let v = match t {
                RateType::Percent => parse_percent(raw),
                RateType::Fixed => parse_money(&site, raw),
            };
            if v.is_none() {
                errors.add(field, &tr.t("panel.err.invalid_value"));
            }
            v.map(Some)
        };
    let l1 = parse_ov(&form.l1, l1t, "l1_value_override", &mut errors);
    let l2 = parse_ov(&form.l2, l2t, "l2_value_override", &mut errors);
    if !errors.any() {
        let status = match form.status.as_str() {
            "pending" => AffiliateStatus::Pending,
            "blocked" => AffiliateStatus::Blocked,
            _ => AffiliateStatus::Active,
        };
        let patch = AffiliatePatch {
            name: Some(form.name.clone()),
            status: Some(status),
            l1_value_override: l1,
            l2_value_override: l2,
        };
        match affiliates::update(&state.db, &cx.ctx, &id, patch).await {
            Ok(_) => {
                return Ok(super::done(
                    &format!("/panel/s/{}/affiliates/{id}", site.slug),
                    "saved",
                ));
            }
            Err(e) => errors.absorb(e, "name")?,
        }
    }
    let mut res = build_detail(&state, cx, current, Some(form), errors, None).await?;
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(res)
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn rotate(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "affiliates", &Q::default()).await?;
    let url = affiliates::rotate_portal(&state.db, &state.cfg, &cx.ctx, &id).await?;
    let a = affiliates::get(&state.db, &cx.ctx, &id).await?;
    let errors = Errors::new(cx.tr);
    let mut res = build_detail(&state, cx, a, None, errors, Some(url)).await?;
    res.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(res)
}
