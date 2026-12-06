//! `/admin`: accounts, plan setter, CSV leads export. Non-admins get a plain 404.
use super::{
    auth::SessionUser,
    panel::{Nav, Opt, Q, flash_msg_tr, nav_for, opt},
    render,
};
use crate::{
    app::AppState,
    error::{AppError, AppResult},
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use tular_core::{Actor, Error, Plan, Tr, accounts, audit, models::AccountSummary, pricing, time};

const PAGE: i64 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin", get(index))
        .route("/admin/plan", post(set_plan))
        .route("/admin/leads.csv", get(leads))
}

/// Everyone but an admin sees "not found", so the page does not advertise itself.
fn require_admin(user: &SessionUser) -> AppResult<()> {
    if user.account.is_admin {
        Ok(())
    } else {
        Err(Error::NotFound.into())
    }
}

pub struct Row {
    pub id: String,
    pub email: String,
    pub name: String,
    pub wa: String,
    pub is_admin: bool,
    pub plan: &'static str,
    pub sites: i64,
    pub conversions: i64,
    pub consent: bool,
    pub created: String,
    pub last_login: String,
}

#[derive(Template)]
#[template(path = "admin/index.html")]
struct AdminPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    rows: Vec<Row>,
    plans: Vec<Opt>,
    page: i64,
    more: bool,
    total_text: String,
}

fn plan_str(p: Plan) -> &'static str {
    match p {
        Plan::Free => "free",
        Plan::Pro => "pro",
        Plan::Business => "business",
        Plan::Selfhost => "selfhost",
    }
}

fn day(ts: i64) -> String {
    time::day_key(ts)
}

#[derive(Deserialize, Default)]
pub struct PageQ {
    page: Option<i64>,
    ok: Option<String>,
}

async fn index(
    State(state): State<AppState>,
    user: SessionUser,
    Query(q): Query<PageQ>,
) -> AppResult<Response> {
    require_admin(&user)?;
    let page = q.page.unwrap_or(1).clamp(1, 10_000);
    let list = accounts::list_all(&state.db, PAGE + 1, (page - 1) * PAGE).await?;
    let more = list.len() as i64 > PAGE;
    let rows: Vec<Row> = list
        .iter()
        .take(PAGE as usize)
        .map(|a: &AccountSummary| Row {
            id: a.id.clone(),
            email: a.email.clone(),
            name: a.name.clone(),
            wa: a.wa.clone(),
            is_admin: a.is_admin,
            plan: plan_str(a.plan),
            sites: a.sites,
            conversions: a.conversions_30d,
            consent: a.marketing_consent,
            created: day(a.created_at),
            last_login: a.last_login_at.map(day).unwrap_or_else(|| "-".into()),
        })
        .collect();
    let tr = Tr::new(user.account.locale);
    let mut nav = nav_for(&state, &user, None, "admin").await?;
    nav.flash = flash_msg_tr(
        tr,
        &Q {
            ok: q.ok.clone().map(|_| "saved".to_string()),
            ..Default::default()
        },
    );
    Ok(render(AdminPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        total_text: tr.tf2(
            "admin.total",
            "n",
            &rows.len().to_string(),
            "page",
            &page.to_string(),
        ),
        rows,
        plans: [Plan::Free, Plan::Pro, Plan::Business, Plan::Selfhost]
            .into_iter()
            .map(|p| opt(plan_str(p), pricing::plan_name(tr.locale(), p)))
            .collect(),
        page,
        more,
    })?
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct PlanPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    account: String,
    #[serde(default)]
    plan: String,
}

async fn set_plan(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<PlanPost>,
) -> AppResult<Response> {
    user.check_csrf(&headers, p.csrf.as_deref())?;
    require_admin(&user)?;
    let plan = match p.plan.as_str() {
        "free" => Plan::Free,
        "pro" => Plan::Pro,
        "business" => Plan::Business,
        "selfhost" => Plan::Selfhost,
        _ => {
            return Err(AppError::new(
                StatusCode::BAD_REQUEST,
                "invalid_plan",
                "unknown plan",
            ));
        }
    };
    let target = accounts::set_plan(&state.db, p.account.trim(), plan).await?;
    audit::log(
        &state.db,
        Some(&target.id),
        None,
        &Actor::Admin(user.account.id.clone()),
        "account.set_plan",
        Some(&target.id),
        serde_json::json!({ "plan": plan_str(plan) }),
    )
    .await?;
    Ok(Redirect::to("/admin?ok=1").into_response())
}

/// CSV cell safe against spreadsheet formula injection and quoting problems.
fn cell(s: &str) -> String {
    let mut v = s.replace(['\r', '\n'], " ");
    if v.starts_with(['=', '+', '-', '@', '\t']) {
        v.insert(0, '\'');
    }
    if v.contains([',', '"']) || v.starts_with('\'') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v
    }
}

async fn leads(State(state): State<AppState>, user: SessionUser) -> AppResult<Response> {
    require_admin(&user)?;
    let mut out =
        String::from("email,name,wa,plan,marketing_consent,sites,created_at,last_login_at\n");
    let mut offset = 0;
    loop {
        let batch = accounts::list_all(&state.db, 500, offset).await?;
        if batch.is_empty() {
            break;
        }
        for a in &batch {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{}\n",
                cell(&a.email),
                cell(&a.name),
                cell(&a.wa),
                plan_str(a.plan),
                if a.marketing_consent { "yes" } else { "no" },
                a.sites,
                time::to_rfc3339(a.created_at),
                a.last_login_at.map(time::to_rfc3339).unwrap_or_default(),
            ));
        }
        offset += batch.len() as i64;
        if (batch.len() as i64) < 500 {
            break;
        }
    }
    let mut res = (StatusCode::OK, out).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"tular-leads.csv\""),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::cell;

    #[test]
    fn csv_cells_are_safe() {
        assert_eq!(cell("a@b.c"), "a@b.c");
        assert_eq!(cell("=SUM(A1)"), "\"'=SUM(A1)\"");
        assert_eq!(cell("Rina, Jakarta"), "\"Rina, Jakarta\"");
        assert_eq!(cell("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
