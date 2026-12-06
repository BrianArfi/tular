//! `/panel/s/{slug}`: stat tiles, 30-day chart (server-rendered SVG), funnel, top affiliates, slots.
use super::{Cx, Nav, Q, compact, fmt_int, pct_label, short_day};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    extract::{Path, Query, State},
    response::{IntoResponse, Response},
};
use tular_core::{Site, time};
use tular_promo::{PromoStatus, promos};
use tular_referral::{DailyPoint, stats};

pub struct Tile {
    pub label: String,
    pub value: String,
    pub hint: String,
}

pub struct FunnelStep {
    pub label: String,
    pub value: String,
    pub aria: String,
    pub w: i64,
}

pub struct SlotBar {
    pub id: String,
    pub name: String,
    pub text: String,
    pub limited: bool,
    pub w: i64,
    pub tone: &'static str,
}

pub struct TopRow {
    pub id: String,
    pub name: String,
    pub code: String,
    pub orders: String,
    pub revenue: String,
    pub commission: String,
}

#[derive(Template)]
#[template(path = "panel/overview.html")]
struct OverviewPage {
    csrf: Option<String>,
    nav: Nav,
    tiles: Vec<Tile>,
    chart: String,
    chart_range: String,
    orders_total: i64,
    funnel: Vec<FunnelStep>,
    slot_bars: Vec<SlotBar>,
    top: Vec<TopRow>,
    fresh: bool,
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "overview", &q).await?;
    let now = time::now();
    let from = now - 29 * 86_400;
    let from = from - from.rem_euclid(86_400);
    let o = stats::overview(&state.db, &cx.ctx, from, now).await?;
    let all_promos = promos::list(&state.db, &cx.ctx, Some(PromoStatus::Active)).await?;

    let site = cx.site();
    let tiles = vec![
        Tile {
            label: "Omzet".into(),
            value: cx.money(o.revenue),
            hint: "30 hari".into(),
        },
        Tile {
            label: "Order".into(),
            value: fmt_int(o.orders),
            hint: "30 hari".into(),
        },
        Tile {
            label: "Diskon diberikan".into(),
            value: cx.money(o.discount_total),
            hint: "30 hari".into(),
        },
        Tile {
            label: "Klik".into(),
            value: fmt_int(o.clicks),
            hint: format!("{} unik", fmt_int(o.unique_clicks)),
        },
        Tile {
            label: "Konversi".into(),
            value: pct_label(o.conversion_rate_bp),
            hint: "order dari klik unik".into(),
        },
        Tile {
            label: "Komisi tertahan".into(),
            value: cx.money(o.commissions_pending),
            hint: "masih masa tunggu".into(),
        },
        Tile {
            label: "Komisi siap".into(),
            value: cx.money(o.commissions_approved),
            hint: if o.payouts_requested > 0 {
                format!("{} diminta cair", cx.money(o.payouts_requested))
            } else {
                "bisa diminta cair".into()
            },
        },
        Tile {
            label: "Komisi dibayar".into(),
            value: cx.money(o.commissions_paid),
            hint: "total".into(),
        },
    ];

    let chart = chart_svg(site, &o.daily);
    let chart_range = match (o.daily.first(), o.daily.last()) {
        (Some(a), Some(b)) => format!("{} sampai {}", short_day(&a.day), short_day(&b.day)),
        _ => String::new(),
    };

    let max_f = o.clicks.max(o.orders).max(1);
    let w_of = |v: i64| -> i64 { (v * 300 / max_f).clamp(if v > 0 { 4 } else { 0 }, 300) };
    let funnel = vec![
        FunnelStep {
            label: "Klik link referral".into(),
            value: fmt_int(o.clicks),
            aria: format!("{} klik", o.clicks),
            w: w_of(o.clicks),
        },
        FunnelStep {
            label: "Pengunjung unik".into(),
            value: fmt_int(o.unique_clicks),
            aria: format!("{} pengunjung unik", o.unique_clicks),
            w: w_of(o.unique_clicks),
        },
        FunnelStep {
            label: "Order".into(),
            value: fmt_int(o.orders),
            aria: format!("{} order", o.orders),
            w: w_of(o.orders),
        },
    ];

    let slot_bars: Vec<SlotBar> = all_promos
        .iter()
        .map(|p| match (p.slots_total, p.slots_remaining) {
            (Some(total), Some(rem)) => {
                let taken = (total - rem).clamp(0, total);
                SlotBar {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    text: format!("Sisa {rem} dari {total}"),
                    limited: true,
                    w: taken * 300 / total.max(1),
                    tone: if rem == 0 {
                        "full"
                    } else if rem * 5 <= total {
                        "warn"
                    } else {
                        ""
                    },
                }
            }
            _ => SlotBar {
                id: p.id.clone(),
                name: p.name.clone(),
                text: "Tanpa batas slot".into(),
                limited: false,
                w: 0,
                tone: "",
            },
        })
        .collect();

    let top = o
        .top_affiliates
        .iter()
        .map(|a| TopRow {
            id: a.id.clone(),
            name: a.name.clone(),
            code: a.code.clone(),
            orders: fmt_int(a.orders),
            revenue: cx.money(a.revenue),
            commission: cx.money(a.commission),
        })
        .collect();

    Ok(render(OverviewPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tiles,
        chart,
        chart_range,
        orders_total: o.orders,
        funnel,
        slot_bars,
        top,
        fresh: all_promos.is_empty() && o.orders == 0,
    })?
    .into_response())
}

/// Round `v` up to 1, 2 or 5 times a power of ten.
fn nice_max(v: i64) -> i64 {
    if v <= 0 {
        return 1;
    }
    let mut p = 1_i64;
    while p * 10 <= v {
        p *= 10;
    }
    for m in [1, 2, 5, 10] {
        if v <= p * m {
            return p * m;
        }
    }
    p * 10
}

/// Accessible bar chart of revenue per day. No script, colors come from CSS classes.
pub fn chart_svg(site: &Site, days: &[DailyPoint]) -> String {
    use std::fmt::Write;
    const W: f64 = 720.0;
    const H: f64 = 230.0;
    const LEFT: f64 = 76.0;
    const RIGHT: f64 = 8.0;
    const TOP: f64 = 12.0;
    const BOTTOM: f64 = 28.0;
    let plot_w = W - LEFT - RIGHT;
    let plot_h = H - TOP - BOTTOM;
    let n = days.len().max(1) as f64;
    let max = nice_max(days.iter().map(|d| d.revenue).max().unwrap_or(0));
    let total: i64 = days.iter().map(|d| d.revenue).sum();
    let orders: i64 = days.iter().map(|d| d.orders).sum();
    let desc = format!(
        "Diagram batang omzet harian. Total {} dari {} order dalam {} hari.",
        super::fmt_money(site, total),
        orders,
        days.len()
    );
    let mut s = String::new();
    let _ = write!(
        s,
        "<svg class=\"chart\" viewBox=\"0 0 {W} {H}\" role=\"img\" aria-labelledby=\"chart-title chart-desc\" preserveAspectRatio=\"xMidYMid meet\">"
    );
    let _ = write!(
        s,
        "<title id=\"chart-title\">Omzet per hari, 30 hari terakhir</title><desc id=\"chart-desc\">{desc}</desc>"
    );
    for i in 0..=2 {
        let frac = i as f64 / 2.0;
        let y = TOP + plot_h * (1.0 - frac);
        let label = compact((max as f64 * frac) as i64);
        let _ = write!(
            s,
            "<line class=\"chart-grid\" x1=\"{LEFT}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\"/><text class=\"chart-axis\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{label}</text>",
            W - RIGHT,
            LEFT - 6.0,
            y + 4.0
        );
    }
    let slot = plot_w / n;
    let bar_w = (slot * 0.68).max(2.0);
    for (i, d) in days.iter().enumerate() {
        let h = (d.revenue as f64 / max as f64 * plot_h).max(if d.revenue > 0 { 1.5 } else { 0.0 });
        if h <= 0.0 {
            continue;
        }
        let x = LEFT + slot * i as f64 + (slot - bar_w) / 2.0;
        let y = TOP + plot_h - h;
        let _ = write!(
            s,
            "<rect class=\"chart-bar\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bar_w:.1}\" height=\"{h:.1}\" rx=\"2\"><title>{}: {}, {} order</title></rect>",
            short_day(&d.day),
            super::fmt_money(site, d.revenue),
            d.orders
        );
    }
    let ticks = [0usize, days.len() / 2, days.len().saturating_sub(1)];
    for (k, idx) in ticks.iter().enumerate() {
        if let Some(d) = days.get(*idx) {
            let x = LEFT + slot * *idx as f64 + slot / 2.0;
            let anchor = match k {
                0 => "start",
                2 => "end",
                _ => "middle",
            };
            let x = match k {
                0 => LEFT,
                2 => W - RIGHT,
                _ => x,
            };
            let _ = write!(
                s,
                "<text class=\"chart-axis\" x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"{anchor}\">{}</text>",
                H - 8.0,
                short_day(&d.day)
            );
        }
    }
    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_max_rounds_up() {
        assert_eq!(nice_max(0), 1);
        assert_eq!(nice_max(199_000), 200_000);
        assert_eq!(nice_max(250_000), 500_000);
        assert_eq!(nice_max(1_000_000), 1_000_000);
        assert_eq!(nice_max(1_000_001), 2_000_000);
    }
}
