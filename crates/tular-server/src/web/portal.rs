//! Affiliate portal (`/a/{token}`), portal login (`/a/login/{slug}`), signup (`/j/{slug}`).
//!
//! The portal has no session: the secret token in the URL is the credential. Its forms carry a
//! CSRF token derived from the server secret and that URL token. The public forms (login,
//! signup) carry a token derived from the server secret, the page and the current UTC day.
use super::labels;
use super::{
    panel::{Errors, FlashMsg, Opt, Q, opt},
    render,
};
use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use serde::Deserialize;
use tular_core::{
    Actor, Config, Error, Site, SiteCtx, Tr, accounts,
    crypto::{constant_time_eq, hmac_sha256_hex},
    limits, sites, time,
};
use tular_referral::{
    AffiliateStatus, CommissionFilter, CommissionKind, PayoutDetails, affiliates, commissions,
    payouts, program,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/a/{token}", get(home).post(act))
        .route("/a/login/{slug}", get(login_page).post(login_submit))
        .route("/j/{slug}", get(join_page).post(join_submit))
        .merge(super::redirect::routes())
}

// ---------------------------------------------------------------- csrf

fn key(cfg: &Config) -> Vec<u8> {
    cfg.secret_key.clone().unwrap_or_default().into_bytes()
}

fn portal_csrf(cfg: &Config, token: &str) -> String {
    hmac_sha256_hex(&key(cfg), format!("portal-csrf:{token}").as_bytes())
}

fn public_csrf(cfg: &Config, scope: &str, day: &str) -> String {
    hmac_sha256_hex(&key(cfg), format!("public-csrf:{scope}:{day}").as_bytes())
}

fn public_token(cfg: &Config, scope: &str) -> String {
    public_csrf(cfg, scope, &time::day_key(time::now()))
}

/// Accepts today's and yesterday's token so a form opened before midnight UTC still works.
fn public_ok(cfg: &Config, scope: &str, got: &Option<String>) -> bool {
    let Some(got) = got.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    let now = time::now();
    [now, now - 86_400]
        .iter()
        .any(|t| constant_time_eq(got, &public_csrf(cfg, scope, &time::day_key(*t))))
}

fn no_store(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

// ---------------------------------------------------------------- portal home

pub struct Tile {
    pub label: String,
    pub value: String,
    pub hint: String,
}

pub struct KitView {
    pub link: String,
    pub code: String,
    pub message: String,
    pub wa_url: String,
    pub telegram_url: String,
    pub x_url: String,
    pub friend_line: String,
}

pub struct RefRow {
    pub name: String,
    pub level: i64,
    pub commission: String,
    pub status_label: &'static str,
    pub status_tone: &'static str,
    pub when: String,
}

pub struct ComRow {
    pub kind: String,
    pub amount: String,
    pub status_label: &'static str,
    pub status_tone: &'static str,
    pub approve: String,
}

pub struct PayRow {
    pub when: String,
    pub amount: String,
    pub status_label: &'static str,
    pub status_tone: &'static str,
    pub note: String,
}

#[derive(Default, Clone)]
pub struct DetailsForm {
    pub method: String,
    pub provider: String,
    pub account_number: String,
    pub account_name: String,
}

#[derive(Template)]
#[template(path = "portal/home.html")]
struct HomePage {
    tr: Tr,
    csrf: Option<String>,
    csrf_token: String,
    token: String,
    site_name: String,
    name: String,
    status_label: &'static str,
    status_tone: &'static str,
    active: bool,
    inactive_note: String,
    flash: Option<FlashMsg>,
    tiles: Vec<Tile>,
    kit: KitView,
    referrals: Vec<RefRow>,
    commissions: Vec<ComRow>,
    payouts: Vec<PayRow>,
    available: String,
    min_text: String,
    can_request: bool,
    why_no: String,
    form: DetailsForm,
    errors: Errors,
    methods: Vec<Opt>,
    details_note: String,
    branding: bool,
    base_url: String,
}

/// Message for an engine error code, in the site language.
fn explain(tr: &Tr, code: &str) -> String {
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
        return tr.t("portal.err.generic");
    }
    let key = format!("portal.err.{code}");
    let text = tr.t(&key);
    if text == key {
        tr.t("portal.err.generic")
    } else {
        text
    }
}

/// Same idea as `Errors::absorb`, but the messages follow the site language.
fn absorb(errors: &mut Errors, tr: &Tr, e: Error, default_field: &str) -> AppResult<()> {
    match e {
        Error::Validation { field, code, .. } => {
            let f = field.unwrap_or_else(|| default_field.to_string());
            errors.add(&f, &explain(tr, &code));
            Ok(())
        }
        Error::Conflict(_) => {
            errors.add(default_field, &explain(tr, "conflict"));
            Ok(())
        }
        Error::LimitExceeded { .. } => {
            errors.add("", &explain(tr, "limit"));
            Ok(())
        }
        other => Err(AppError::from(other)),
    }
}

fn portal_flash(q: &Q, tr: &Tr) -> Option<FlashMsg> {
    if let Some(code) = q.err.as_deref() {
        return Some(FlashMsg {
            kind: "error",
            text: explain(tr, code),
        });
    }
    match q.ok.as_deref() {
        Some("requested") => Some(FlashMsg {
            kind: "ok",
            text: tr.t("portal.flash.requested"),
        }),
        Some("details") => Some(FlashMsg {
            kind: "ok",
            text: tr.t("portal.flash.details"),
        }),
        _ => None,
    }
}

/// Date and time of an RFC 3339 stamp in the site time zone and language.
fn when(tr: &Tr, site: &Site, rfc: &str) -> String {
    time::parse_rfc3339(rfc)
        .map(|t| tr.datetime(t, &site.timezone))
        .unwrap_or_default()
}

async fn page_for(
    state: &AppState,
    token: &str,
    q: Option<&Q>,
    form: Option<DetailsForm>,
    errors: Errors,
) -> AppResult<Response> {
    let (site, aff) = affiliates::by_portal_token(&state.db, token).await?;
    let tr = Tr::new(site.locale);
    let flash = q.and_then(|q| portal_flash(q, &tr));
    let owner = accounts::get(&state.db, &site.account_id).await?;
    let ctx = SiteCtx {
        site: site.clone(),
        account: owner.clone(),
        actor: Actor::Affiliate(aff.id.clone()),
        key_kind: None,
    };
    let prog = program::get(&state.db, &ctx).await?;
    let kit = affiliates::share_kit(&state.db, &state.cfg, &site, &owner, &aff.id).await?;
    let st = affiliates::stats(&state.db, &site.id, &aff.id).await?;
    let refs = affiliates::referrals(&state.db, &site.id, &aff.id, 30).await?;
    let coms = commissions::list(
        &state.db,
        &ctx,
        CommissionFilter {
            affiliate_id: Some(aff.id.clone()),
            ..Default::default()
        },
        30,
        None,
    )
    .await?;
    let pays = payouts::list_for_affiliate(&state.db, &site.id, &aff.id).await?;

    let exp = u32::try_from(site.currency_exponent).unwrap_or(0);
    let m = |v: i64| tr.money(v, &site.currency, exp);
    let min_payout = prog.as_ref().map(|p| p.min_payout).unwrap_or(0);
    let active = aff.status == AffiliateStatus::Active;
    let (can_request, why_no) = if !active {
        (false, tr.t("portal.pay.not_active"))
    } else if !aff.has_payout_details {
        (false, tr.t("portal.pay.need_details"))
    } else if st.available <= 0 || st.available < min_payout {
        (
            false,
            tr.tf(
                "portal.pay.below_min",
                &[("min", &m(min_payout)), ("now", &m(st.available.max(0)))],
            ),
        )
    } else {
        (true, String::new())
    };
    let loc = site.locale;
    let (status_label, status_tone) = labels::affiliate_l(loc, aff.status);
    let friend_line = tr.tf(
        "portal.share.friend_line",
        &[
            ("discount", &kit.friend_discount),
            ("commission", &kit.commission),
        ],
    );
    let tiles = vec![
        Tile {
            label: tr.t("portal.tile.clicks"),
            value: tr.int(st.clicks),
            hint: tr.tf1("portal.tile.clicks_hint", "n", &tr.int(st.unique_clicks)),
        },
        Tile {
            label: tr.t("portal.tile.people"),
            value: tr.int(st.referrals_l1 + st.referrals_l2),
            hint: tr.tf1("portal.tile.people_hint", "n", &tr.int(st.referrals_l1)),
        },
        Tile {
            label: tr.t("portal.tile.pending"),
            value: m(st.pending),
            hint: tr.t("portal.tile.pending_hint"),
        },
        Tile {
            label: tr.t("portal.tile.available"),
            value: m(st.available.max(0)),
            hint: String::new(),
        },
        Tile {
            label: tr.t("portal.tile.paid"),
            value: m(st.paid),
            hint: String::new(),
        },
    ];
    let page = HomePage {
        tr,
        csrf: None,
        csrf_token: portal_csrf(&state.cfg, token),
        token: token.to_string(),
        site_name: site.name.clone(),
        name: aff.name.clone(),
        status_label,
        status_tone,
        active,
        inactive_note: match aff.status {
            AffiliateStatus::Pending => tr.t("portal.inactive.pending"),
            _ => tr.t("portal.inactive.blocked"),
        },
        flash,
        tiles,
        kit: KitView {
            link: kit.link.clone(),
            code: kit.code.clone(),
            message: kit.message.clone(),
            wa_url: kit.wa_url.clone(),
            telegram_url: kit.telegram_url.clone(),
            x_url: kit.x_url.clone(),
            friend_line,
        },
        referrals: refs
            .iter()
            .map(|r| RefRow {
                name: r.name_masked.clone(),
                level: r.level,
                commission: m(r.commission),
                status_label: labels::referral_l(loc, &r.status, &r.commission_status).0,
                status_tone: labels::referral_l(loc, &r.status, &r.commission_status).1,
                when: when(&tr, &site, &r.occurred_at),
            })
            .collect(),
        commissions: coms
            .data
            .iter()
            .map(|c| ComRow {
                kind: match c.kind {
                    CommissionKind::Commission => {
                        if c.level == 2 {
                            tr.t("portal.com.level2")
                        } else {
                            tr.t("portal.com.level1")
                        }
                    }
                    CommissionKind::Adjustment => tr.t("portal.com.adjustment"),
                },
                amount: m(c.amount),
                status_label: labels::commission_l(loc, c.status).0,
                status_tone: labels::commission_l(loc, c.status).1,
                approve: when(&tr, &site, &c.approve_at),
            })
            .collect(),
        payouts: pays
            .iter()
            .map(|p| PayRow {
                when: when(&tr, &site, &p.requested_at),
                amount: m(p.amount),
                status_label: labels::payout_l(loc, p.status).0,
                status_tone: labels::payout_l(loc, p.status).1,
                note: p.note.clone(),
            })
            .collect(),
        available: m(st.available.max(0)),
        min_text: if min_payout > 0 {
            tr.tf1("portal.pay.min", "amount", &m(min_payout))
        } else {
            String::new()
        },
        can_request,
        why_no,
        form: form.unwrap_or_else(|| DetailsForm {
            method: "bank".into(),
            ..Default::default()
        }),
        errors,
        methods: vec![
            opt("bank", &tr.t("portal.details.method_bank")),
            opt("ewallet", &tr.t("portal.details.method_ewallet")),
        ],
        details_note: if aff.has_payout_details {
            tr.t("portal.details.saved_note")
        } else {
            tr.t("portal.details.new_note")
        },
        branding: limits::branding_on(&state.cfg, &owner, &site),
        base_url: state.cfg.base_url.clone(),
    };
    Ok(no_store(render(page)?.into_response()))
}

async fn home(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    page_for(&state, &token, Some(&q), None, Errors::default()).await
}

#[derive(Deserialize, Default)]
pub struct ActPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default, rename = "do")]
    action: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    account_number: String,
    #[serde(default)]
    account_name: String,
}

async fn act(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Form(p): Form<ActPost>,
) -> AppResult<Response> {
    let expect = portal_csrf(&state.cfg, &token);
    let ok = p
        .csrf
        .as_deref()
        .is_some_and(|c| !c.is_empty() && constant_time_eq(c, &expect));
    if !ok {
        return Err(AppError::csrf());
    }
    let (site, aff) = affiliates::by_portal_token(&state.db, &token).await?;
    let tr = Tr::new(site.locale);
    let back = format!("/a/{token}");
    match p.action.as_str() {
        "payout" => {
            match payouts::request(&state.db, &state.cfg, &state.secrets, &site.id, &aff.id).await {
                Ok(_) => Ok(Redirect::to(&format!("{back}?ok=requested")).into_response()),
                Err(Error::Validation { code, .. }) => {
                    Ok(Redirect::to(&format!("{back}?err={code}")).into_response())
                }
                Err(Error::Conflict(_)) => {
                    Ok(Redirect::to(&format!("{back}?err=conflict")).into_response())
                }
                Err(e) => Err(e.into()),
            }
        }
        "details" => {
            let form = DetailsForm {
                method: p.method.trim().to_lowercase(),
                provider: p.provider.trim().into(),
                account_number: p.account_number.trim().into(),
                account_name: p.account_name.trim().into(),
            };
            let mut errors = Errors::default();
            if form.provider.is_empty() {
                errors.add("provider", &tr.t("portal.details.err_provider"));
            }
            if form.account_number.is_empty() {
                errors.add("account_number", &tr.t("portal.details.err_number"));
            }
            if form.account_name.is_empty() {
                errors.add("account_name", &tr.t("portal.details.err_name"));
            }
            if !errors.any() {
                let details = PayoutDetails {
                    method: form.method.clone(),
                    provider: form.provider.clone(),
                    account_number: form.account_number.clone(),
                    account_name: form.account_name.clone(),
                };
                match affiliates::set_payout_details(
                    &state.db,
                    &state.secrets,
                    &site.id,
                    &aff.id,
                    details,
                )
                .await
                {
                    Ok(()) => {
                        return Ok(Redirect::to(&format!("{back}?ok=details")).into_response());
                    }
                    Err(e) => absorb(&mut errors, &tr, e, "account_number")?,
                }
            }
            let mut res = page_for(&state, &token, None, Some(form), errors).await?;
            *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
            Ok(res)
        }
        _ => Err(Error::NotFound.into()),
    }
}

// ---------------------------------------------------------------- portal login

#[derive(Template)]
#[template(path = "portal/login.html")]
struct LoginPage {
    tr: Tr,
    csrf: Option<String>,
    csrf_token: String,
    slug: String,
    site_name: String,
    sent: bool,
    error: String,
}

async fn login_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> AppResult<Response> {
    let site = sites::by_slug(&state.db, &slug).await?;
    Ok(no_store(
        render(LoginPage {
            tr: Tr::new(site.locale),
            csrf: None,
            csrf_token: public_token(&state.cfg, &format!("login:{}", site.slug)),
            slug: site.slug,
            site_name: site.name,
            sent: false,
            error: String::new(),
        })?
        .into_response(),
    ))
}

#[derive(Deserialize, Default)]
pub struct LoginPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    email: String,
}

async fn login_submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Form(p): Form<LoginPost>,
) -> AppResult<Response> {
    let site = sites::by_slug(&state.db, &slug).await?;
    let scope = format!("login:{}", site.slug);
    if !public_ok(&state.cfg, &scope, &p.csrf) {
        return Err(AppError::csrf());
    }
    if p.email.trim().is_empty() {
        let tr = Tr::new(site.locale);
        let mut res = render(LoginPage {
            tr,
            csrf: None,
            csrf_token: public_token(&state.cfg, &scope),
            slug: site.slug,
            site_name: site.name,
            sent: false,
            error: tr.t("portal.login.err_email"),
        })?
        .into_response();
        *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
        return Ok(no_store(res));
    }
    // Always the same answer, whether or not the email is an affiliate.
    affiliates::request_portal_link(
        &state.db,
        &state.cfg,
        &*state.mailer,
        &site.slug,
        p.email.trim(),
    )
    .await?;
    Ok(no_store(
        render(LoginPage {
            tr: Tr::new(site.locale),
            csrf: None,
            csrf_token: String::new(),
            slug: site.slug,
            site_name: site.name,
            sent: true,
            error: String::new(),
        })?
        .into_response(),
    ))
}

// ---------------------------------------------------------------- signup

pub struct JoinDone {
    pub title: String,
    pub text: String,
    pub portal_url: String,
}

#[derive(Default, Clone)]
pub struct JoinForm {
    pub name: String,
    pub email: String,
    pub phone: String,
    pub parent_code: String,
}

#[derive(Template)]
#[template(path = "portal/join.html")]
struct JoinPage {
    tr: Tr,
    csrf: Option<String>,
    csrf_token: String,
    slug: String,
    site_name: String,
    open: bool,
    offer: String,
    form: JoinForm,
    errors: Errors,
    done: Option<JoinDone>,
    branding: bool,
    base_url: String,
}

#[derive(Deserialize, Default)]
pub struct JoinQuery {
    #[serde(rename = "ref")]
    ref_code: Option<String>,
}

async fn join_view(
    state: &AppState,
    site: &Site,
    form: JoinForm,
    errors: Errors,
    done: Option<JoinDone>,
) -> AppResult<JoinPage> {
    let owner = accounts::get(&state.db, &site.account_id).await?;
    let ctx = SiteCtx {
        site: site.clone(),
        account: owner.clone(),
        actor: Actor::System,
        key_kind: None,
    };
    let prog = program::get(&state.db, &ctx).await?;
    let open = prog
        .as_ref()
        .is_some_and(|p| p.open_signup && p.status == tular_referral::ProgramStatus::Active);
    let tr = Tr::new(site.locale);
    let offer = match &prog {
        Some(p) => tr.tf1(
            "portal.join.offer",
            "rate",
            &tular_referral::templates::rate_text(
                site.locale,
                match p.l1_type {
                    tular_referral::RateType::Percent => "percent",
                    tular_referral::RateType::Fixed => "fixed",
                },
                p.l1_value,
                &site.currency,
                site.currency_exponent.max(0) as u32,
            ),
        ),
        None => String::new(),
    };
    Ok(JoinPage {
        tr,
        csrf: None,
        csrf_token: public_token(&state.cfg, &format!("join:{}", site.slug)),
        slug: site.slug.clone(),
        site_name: site.name.clone(),
        open,
        offer,
        form,
        errors,
        done,
        branding: limits::branding_on(&state.cfg, &owner, site),
        base_url: state.cfg.base_url.clone(),
    })
}

async fn join_page(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<JoinQuery>,
) -> AppResult<Response> {
    let site = sites::by_slug(&state.db, &slug).await?;
    let form = JoinForm {
        parent_code: q
            .ref_code
            .map(|c| c.trim().to_uppercase())
            .filter(|c| {
                c.len() <= 40
                    && c.chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            })
            .unwrap_or_default(),
        ..Default::default()
    };
    let page = join_view(&state, &site, form, Errors::default(), None).await?;
    Ok(no_store(render(page)?.into_response()))
}

#[derive(Deserialize, Default)]
pub struct JoinPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default)]
    parent_code: String,
}

async fn join_submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Form(p): Form<JoinPost>,
) -> AppResult<Response> {
    let site = sites::by_slug(&state.db, &slug).await?;
    if !public_ok(&state.cfg, &format!("join:{}", site.slug), &p.csrf) {
        return Err(AppError::csrf());
    }
    let form = JoinForm {
        name: p.name.trim().into(),
        email: p.email.trim().into(),
        phone: p.phone.trim().into(),
        parent_code: p.parent_code.trim().to_uppercase(),
    };
    let tr = Tr::new(site.locale);
    let mut errors = Errors::default();
    if form.name.is_empty() {
        errors.add("name", &tr.t("portal.join.err_name"));
    }
    if form.email.is_empty() && form.phone.is_empty() {
        errors.add("email", &tr.t("portal.join.err_contact"));
    }
    if !errors.any() {
        fn opt_s(s: &str) -> Option<&str> {
            if s.is_empty() { None } else { Some(s) }
        }
        match affiliates::signup(
            &state.db,
            &state.cfg,
            &state.secrets,
            &site.slug,
            &form.name,
            opt_s(&form.email),
            opt_s(&form.phone),
            opt_s(&form.parent_code),
        )
        .await
        {
            Ok(c) => {
                let pending = c.affiliate.status == AffiliateStatus::Pending;
                let done = JoinDone {
                    title: if pending {
                        tr.t("portal.join.done_pending")
                    } else {
                        tr.t("portal.join.done_active")
                    },
                    text: if pending {
                        tr.t("portal.join.done_pending_text")
                    } else {
                        tr.tf1(
                            "portal.join.done_active_text",
                            "code",
                            &c.affiliate.code,
                        )
                    },
                    portal_url: c.portal_url,
                };
                let page = join_view(
                    &state,
                    &site,
                    JoinForm::default(),
                    Errors::default(),
                    Some(done),
                )
                .await?;
                return Ok(no_store(render(page)?.into_response()));
            }
            Err(Error::NotFound | Error::Forbidden) => {
                errors.add("", &tr.t("portal.join.err_closed"));
            }
            Err(e) => absorb(&mut errors, &tr, e, "email")?,
        }
    }
    let page = join_view(&state, &site, form, errors, None).await?;
    let mut res = render(page)?.into_response();
    *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    Ok(no_store(res))
}
