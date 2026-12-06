//! `/panel/s/{slug}/payouts`: requests from affiliates, mark paid or reject.
use super::{Cx, Nav, Q, csrf, done, failed, show_rfc};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tular_referral::{PayoutStatus, payouts};

pub struct Tab {
    pub value: &'static str,
    pub label: &'static str,
    pub on: bool,
}

pub struct Row {
    pub id: String,
    pub name: String,
    pub when: String,
    pub amount: String,
    pub status_label: &'static str,
    pub status_tone: &'static str,
    pub destination: String,
    pub note: String,
    pub open: bool,
}

#[derive(Template)]
#[template(path = "panel/payouts.html")]
struct PayoutsPage {
    csrf: Option<String>,
    nav: Nav,
    tabs: Vec<Tab>,
    rows: Vec<Row>,
    next: Option<String>,
    status: String,
    empty_title: &'static str,
}

pub async fn list(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "payouts", &q).await?;
    let status = match q.status.as_deref() {
        Some("paid") => "paid",
        Some("rejected") => "rejected",
        Some("all") => "all",
        _ => "requested",
    };
    let filter = match status {
        "paid" => Some(PayoutStatus::Paid),
        "rejected" => Some(PayoutStatus::Rejected),
        "requested" => Some(PayoutStatus::Requested),
        _ => None,
    };
    let page = payouts::list_with_destination(
        &state.db,
        &state.secrets,
        &cx.ctx,
        filter,
        50,
        q.cursor.as_deref(),
    )
    .await?;
    let site = cx.site().clone();
    let rows = page
        .data
        .iter()
        .map(|p| {
            let (status_label, status_tone) = match p.status {
                PayoutStatus::Requested => ("Diminta", "amber"),
                PayoutStatus::Paid => ("Dibayar", "green"),
                PayoutStatus::Rejected => ("Ditolak", "red"),
            };
            Row {
                id: p.id.clone(),
                name: p.affiliate_name.clone(),
                when: show_rfc(&site, &p.requested_at),
                amount: super::fmt_money(&site, p.amount),
                status_label,
                status_tone,
                destination: match &p.destination {
                    Some(d) => format!(
                        "{} {} {}, a.n. {}",
                        if d.method == "bank" {
                            "Bank"
                        } else {
                            "E-wallet"
                        },
                        d.provider,
                        d.account_number,
                        d.account_name
                    ),
                    None => "Data pembayaran gak bisa dibuka".into(),
                },
                note: p.note.clone(),
                open: p.status == PayoutStatus::Requested,
            }
        })
        .collect();
    let tab = |value: &'static str, label: &'static str| Tab {
        value,
        label,
        on: value == status,
    };
    Ok(render(PayoutsPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tabs: vec![
            tab("requested", "Diminta"),
            tab("paid", "Dibayar"),
            tab("rejected", "Ditolak"),
            tab("all", "Semua"),
        ],
        rows,
        next: page.next_cursor,
        status: status.to_string(),
        empty_title: match status {
            "requested" => "Belum ada permintaan cair",
            _ => "Gak ada data di filter ini",
        },
    })?
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct NotePost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    note: String,
}

pub async fn mark_paid(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<NotePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "payouts", &Q::default()).await?;
    let back = format!("/panel/s/{}/payouts", cx.site().slug);
    match payouts::mark_paid(&state.db, &cx.ctx, &id, p.note.trim()).await {
        Ok(_) => Ok(done(&back, "paid")),
        Err(e) => failed(&back, e),
    }
}

pub async fn reject(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<NotePost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "payouts", &Q::default()).await?;
    let back = format!("/panel/s/{}/payouts", cx.site().slug);
    match payouts::reject(&state.db, &cx.ctx, &id, p.note.trim()).await {
        Ok(_) => Ok(done(&back, "rejected")),
        Err(e) => failed(&back, e),
    }
}
