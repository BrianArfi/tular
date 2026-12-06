//! Dashboard pages (contract section 9). Shared helpers live here, one module per page group.
use crate::{
    app::AppState,
    error::{AppError, AppResult},
    web::auth::SessionUser,
};
use axum::{
    Router,
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use tular_core::{Actor, Error, Site, SiteCtx, money, sites};

mod account;
mod affiliates;
mod codes;
mod conversions;
mod integrasi;
mod messages;
mod onboarding;
mod overview;
mod payouts;
mod program;
mod promos;
mod settings;
mod webhooks;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/onboarding",
            get(onboarding::page).post(onboarding::submit),
        )
        .route("/panel", get(home))
        .route(
            "/panel/sites/new",
            get(onboarding::new_site_page).post(onboarding::new_site_submit),
        )
        .route("/panel/account", get(account::page))
        .route("/panel/account/profile", post(account::profile))
        .route("/panel/account/export.json", get(account::export))
        .route("/panel/account/delete", post(account::delete))
        .route("/panel/s/{slug}", get(overview::page))
        .route("/panel/s/{slug}/promos", get(promos::list))
        .route(
            "/panel/s/{slug}/promos/new",
            get(promos::new_page).post(promos::create),
        )
        .route(
            "/panel/s/{slug}/promos/{id}",
            get(promos::edit_page).post(promos::update),
        )
        .route("/panel/s/{slug}/promos/{id}/slots", get(promos::slots))
        .route(
            "/panel/s/{slug}/codes",
            get(codes::list).post(codes::create),
        )
        .route("/panel/s/{slug}/codes/{id}/status", post(codes::set_status))
        .route(
            "/panel/s/{slug}/program",
            get(program::page).post(program::save),
        )
        .route(
            "/panel/s/{slug}/affiliates",
            get(affiliates::list).post(affiliates::create),
        )
        .route("/panel/s/{slug}/affiliates/{id}", get(affiliates::detail))
        .route(
            "/panel/s/{slug}/affiliates/{id}/update",
            post(affiliates::update),
        )
        .route(
            "/panel/s/{slug}/affiliates/{id}/rotate",
            post(affiliates::rotate),
        )
        .route(
            "/panel/s/{slug}/conversions",
            get(conversions::list).post(conversions::create),
        )
        .route(
            "/panel/s/{slug}/conversions/{id}/refund",
            post(conversions::refund),
        )
        .route("/panel/s/{slug}/payouts", get(payouts::list))
        .route(
            "/panel/s/{slug}/payouts/{id}/mark-paid",
            post(payouts::mark_paid),
        )
        .route("/panel/s/{slug}/payouts/{id}/reject", post(payouts::reject))
        .route("/panel/s/{slug}/messages", get(messages::page))
        .route("/panel/s/{slug}/messages/{kind}", post(messages::save))
        .route(
            "/panel/s/{slug}/messages/{kind}/preview",
            post(messages::preview),
        )
        .route(
            "/panel/s/{slug}/messages/{kind}/reset",
            post(messages::reset),
        )
        .route("/panel/s/{slug}/integrasi", get(integrasi::page))
        .route(
            "/panel/s/{slug}/integrasi/keys",
            post(integrasi::create_key),
        )
        .route(
            "/panel/s/{slug}/integrasi/keys/{id}/revoke",
            post(integrasi::revoke_key),
        )
        .route(
            "/panel/s/{slug}/webhooks",
            get(webhooks::page).post(webhooks::create),
        )
        .route(
            "/panel/s/{slug}/webhooks/{id}/delete",
            post(webhooks::delete),
        )
        .route(
            "/panel/s/{slug}/webhooks/{id}/secret",
            post(webhooks::secret),
        )
        .route(
            "/panel/s/{slug}/settings",
            get(settings::page).post(settings::save),
        )
        .route("/panel/s/{slug}/settings/products", post(settings::product))
        .route(
            "/panel/s/{slug}/settings/products/{id}/delete",
            post(settings::product_delete),
        )
}

/// `/panel`: first site, or the onboarding / new-site form.
async fn home(
    axum::extract::State(state): axum::extract::State<AppState>,
    user: SessionUser,
) -> AppResult<Response> {
    if !user.account.onboarded {
        return Ok(Redirect::to("/onboarding").into_response());
    }
    let list = sites::list(&state.db, &user.account.id).await?;
    Ok(match list.first() {
        Some(s) => Redirect::to(&format!("/panel/s/{}", s.slug)).into_response(),
        None => Redirect::to("/panel/sites/new").into_response(),
    })
}

// ---------------------------------------------------------------- shared view bits

pub struct NavSite {
    pub slug: String,
    pub name: String,
}

pub struct FlashMsg {
    pub kind: &'static str,
    pub text: String,
}

/// Data the shared layout needs.
pub struct Nav {
    pub active: &'static str,
    pub site_slug: String,
    pub site_name: String,
    pub email: String,
    pub is_admin: bool,
    pub sites: Vec<NavSite>,
    pub flash: Option<FlashMsg>,
}

/// Query string shared by all panel pages.
#[derive(Deserialize, Default, Debug)]
pub struct Q {
    pub ok: Option<String>,
    pub err: Option<String>,
    pub w: Option<String>,
    pub cursor: Option<String>,
    pub q: Option<String>,
    pub status: Option<String>,
    pub promo: Option<String>,
}

fn ok_text(code: &str) -> Option<&'static str> {
    Some(match code {
        "saved" => "Tersimpan.",
        "created" => "Berhasil dibuat.",
        "deleted" => "Sudah dihapus.",
        "refunded" => "Order di-refund. Komisinya ikut dibalik.",
        "paid" => "Payout ditandai sudah dibayar. Affiliate dapat email.",
        "rejected" => "Payout ditolak. Saldo balik ke affiliate.",
        "revoked" => "Key dicabut. Yang pakai key itu langsung gak bisa masuk.",
        "reset" => "Template balik ke bawaan.",
        "order" => "Order tercatat.",
        "order_replay" => "Order ID itu sudah ada, jadi gak dicatat dua kali.",
        "status" => "Status kode diubah.",
        "profile" => "Profil tersimpan.",
        _ => return None,
    })
}

fn warning_text(code: &str) -> String {
    match code {
        "self_referral" => "Pembeli sama dengan affiliate, jadi komisi gak dihitung.".into(),
        "promo_slots_full" => "Slot promo sudah habis, diskonnya gak dipakai.".into(),
        "over_limit" => "Order ini melewati batas paket bulan ini, tapi tetap dicatat.".into(),
        "code_not_found" => "Kode gak ketemu, jadi gak ada diskon atau komisi.".into(),
        "ref_not_found" => "Kode referral gak ketemu, jadi gak ada komisi.".into(),
        "affiliate_blocked" => "Affiliate diblokir, komisi gak dihitung.".into(),
        "affiliate_pending" => "Affiliate belum disetujui, komisi gak dihitung.".into(),
        "affiliate_not_found" => "Affiliate gak ketemu.".into(),
        "order_id_replayed_with_different_payload" => {
            "Order ID sudah ada dengan isi lain. Yang lama dipertahankan.".into()
        }
        other => format!("Catatan: {other}"),
    }
}

pub fn flash_msg(q: &Q) -> Option<FlashMsg> {
    if let Some(code) = q.err.as_deref() {
        return Some(FlashMsg {
            kind: "error",
            text: explain(code, ""),
        });
    }
    let ok = q.ok.as_deref()?;
    let mut text = ok_text(ok)?.to_string();
    if let Some(w) = q.w.as_deref() {
        for c in w.split(',').filter(|c| {
            !c.is_empty()
                && c.len() < 60
                && c.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
        }) {
            text.push(' ');
            text.push_str(&warning_text(c));
        }
    }
    Some(FlashMsg { kind: "ok", text })
}

/// Everything a site-scoped page needs.
pub struct Cx {
    pub ctx: SiteCtx,
    pub nav: Nav,
    pub csrf: Option<String>,
}

impl Cx {
    /// Resolve `slug` against the logged-in account only (another account's slug is a 404).
    pub async fn open(
        state: &AppState,
        user: &SessionUser,
        slug: &str,
        active: &'static str,
        q: &Q,
    ) -> AppResult<Cx> {
        let ctx = site_ctx(state, user, slug).await?;
        let mut nav = nav_for(state, user, Some(&ctx.site), active).await?;
        nav.flash = flash_msg(q);
        Ok(Cx {
            ctx,
            nav,
            csrf: Some(user.csrf.clone()),
        })
    }

    pub fn site(&self) -> &Site {
        &self.ctx.site
    }

    pub fn money(&self, v: i64) -> String {
        fmt_money(self.site(), v)
    }
}

pub async fn site_ctx(state: &AppState, user: &SessionUser, slug: &str) -> AppResult<SiteCtx> {
    let site = sites::resolve(&state.db, &user.account, slug).await?;
    Ok(SiteCtx {
        site,
        account: user.account.clone(),
        actor: Actor::User(user.account.id.clone()),
        key_kind: None,
    })
}

pub async fn nav_for(
    state: &AppState,
    user: &SessionUser,
    site: Option<&Site>,
    active: &'static str,
) -> AppResult<Nav> {
    let list = sites::list(&state.db, &user.account.id).await?;
    Ok(Nav {
        active,
        site_slug: site.map(|s| s.slug.clone()).unwrap_or_default(),
        site_name: site.map(|s| s.name.clone()).unwrap_or_default(),
        email: user.account.email.clone(),
        is_admin: user.account.is_admin,
        sites: list
            .into_iter()
            .map(|s| NavSite {
                slug: s.slug,
                name: s.name,
            })
            .collect(),
        flash: None,
    })
}

/// Check the CSRF token of a form post.
pub fn csrf(user: &SessionUser, headers: &HeaderMap, field: &Option<String>) -> AppResult<()> {
    user.check_csrf(headers, field.as_deref())
}

/// `303` to `path` with a fixed success code (and optional comma separated warning codes).
pub fn done(path: &str, code: &str) -> Response {
    Redirect::to(&format!("{path}?ok={code}")).into_response()
}

pub fn done_warn(path: &str, code: &str, warnings: &[String]) -> Response {
    if warnings.is_empty() {
        return done(path, code);
    }
    Redirect::to(&format!("{path}?ok={code}&w={}", warnings.join(","))).into_response()
}

/// Action posts (refund, mark paid...): user-fixable errors go back as a flash, others propagate.
pub fn failed(path: &str, e: Error) -> AppResult<Response> {
    match e {
        Error::Validation { code, .. } => {
            Ok(Redirect::to(&format!("{path}?err={code}")).into_response())
        }
        Error::Conflict(_) => Ok(Redirect::to(&format!("{path}?err=conflict")).into_response()),
        Error::LimitExceeded { .. } => {
            Ok(Redirect::to(&format!("{path}?err=limit")).into_response())
        }
        other => Err(AppError::from(other)),
    }
}

// ---------------------------------------------------------------- form errors

#[derive(Default, Clone, Debug)]
pub struct Errors {
    items: Vec<(String, String)>,
}

impl Errors {
    pub fn add(&mut self, field: &str, msg: &str) {
        if !self.items.iter().any(|(f, _)| f == field) {
            self.items.push((field.to_string(), msg.to_string()));
        }
    }

    pub fn of(&self, field: &str) -> String {
        self.items
            .iter()
            .find(|(f, _)| f == field)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    }

    /// Engine field name to the name our form uses.
    pub fn rename(&mut self, from: &str, to: &str) {
        for (f, _) in &mut self.items {
            if f == from {
                *f = to.to_string();
            }
        }
    }

    pub fn any(&self) -> bool {
        !self.items.is_empty()
    }

    /// Message shown at the top of the form: errors that have no field of their own.
    pub fn general(&self) -> String {
        self.of("")
    }

    /// User-fixable engine errors become inline errors; everything else is a real failure.
    pub fn absorb(&mut self, e: Error, default_field: &str) -> AppResult<()> {
        match e {
            Error::Validation {
                field,
                code,
                message: _,
            } => {
                let f = field.unwrap_or_else(|| default_field.to_string());
                let f = field_alias(&f);
                self.add(f, &explain(&code, f));
                Ok(())
            }
            Error::Conflict(_) => {
                self.add(default_field, &explain("conflict", default_field));
                Ok(())
            }
            Error::LimitExceeded { what, limit } => {
                self.add("", &limit_text(&what, limit));
                Ok(())
            }
            other => Err(AppError::from(other)),
        }
    }
}

/// Engine field names to the names used by our forms.
fn field_alias(f: &str) -> &str {
    match f {
        "wa" => "wa",
        "items" => "subtotal",
        "email" | "phone" => f,
        other => other,
    }
}

fn limit_text(what: &str, limit: i64) -> String {
    let what = match what {
        "sites" => "jumlah situs",
        "active_promos" => "promo aktif",
        "conversions_per_month" => "order per bulan",
        "emails_per_month" => "email per bulan",
        "bulk_codes" => "kode massal",
        "csv_export" => "ekspor CSV",
        "remove_branding" => "hapus branding",
        other => other,
    };
    if limit == 0 {
        format!("Fitur {what} belum ada di paket lo. Upgrade lewat halaman Akun.")
    } else {
        format!("Batas paket tercapai: {what} maksimal {limit}. Upgrade lewat halaman Akun.")
    }
}

/// Indonesian text for an engine error code.
pub fn explain(code: &str, _field: &str) -> String {
    match code {
        "invalid_name" => "Nama belum valid. Isi 1 sampai 120 karakter.",
        "invalid_email" => "Format email belum benar.",
        "invalid_phone" => "Nomor belum benar. Contoh: 0812xxxxxxx.",
        "invalid_url" => "URL harus diawali http:// atau https://.",
        "unresolvable_host" => "Alamat itu gak bisa dijangkau. Cek penulisannya.",
        "blocked_destination" => "Alamat itu diblokir. Pakai alamat https yang publik.",
        "invalid_value" => "Angkanya belum valid.",
        "invalid_window" => "Waktu selesai harus setelah waktu mulai.",
        "invalid_code" => "Kode 3 sampai 32 karakter: huruf besar, angka, _ atau -.",
        "code_needs_code_promo" | "promo_not_code_kind" => {
            "Kode cuma bisa dipasang di promo berjenis kode."
        }
        "code_with_count" => "Kode custom gak bisa dipakai bareng jumlah lebih dari 1.",
        "invalid_count" => "Jumlah harus 1 sampai 1000.",
        "invalid_amount" | "invalid_price" => "Nominalnya belum valid.",
        "contact_required" => "Isi email atau nomor WhatsApp pembeli.",
        "invalid_order_id" => "Order ID wajib diisi dan jangan terlalu panjang.",
        "unknown_parent" => "Kode parent gak ketemu di situs ini.",
        "invalid_days" => "Jumlah hari belum valid.",
        "invalid_timezone" => "Zona waktu belum valid. Contoh: Asia/Jakarta.",
        "invalid_origin" => "Origin harus berbentuk https://domain.com tanpa path.",
        "too_many_origins" => "Terlalu banyak origin.",
        "unknown_event" => "Ada event webhook yang gak dikenal.",
        "invalid_account" => "Nomor rekening atau e-wallet belum valid.",
        "below_min_payout" => "Saldo belum sampai minimal payout.",
        "payout_details_required" => "Isi dulu data pembayaran.",
        "invalid_method" => "Pilih bank atau e-wallet.",
        "invalid_provider" => "Isi nama bank atau e-wallet.",
        "invalid_sku" => "SKU wajib diisi, tanpa spasi.",
        "empty_body" => "Isi pesan wajib diisi.",
        "too_long" => "Teksnya kepanjangan.",
        "invalid_delay" => "Jeda jam belum valid.",
        "invalid_slug" => "Slug cuma boleh a-z, angka, dan strip.",
        "invalid_currency" => "Mata uang belum valid.",
        "site_required" => "Pilih situs dulu.",
        "affiliate_not_active" => "Affiliate belum aktif.",
        "conflict" => "Data yang sama sudah ada, misalnya kode, email, atau nomor yang kepakai.",
        "limit" => "Batas paket tercapai. Upgrade lewat halaman Akun.",
        "csrf_invalid" => "Sesi form kedaluwarsa. Muat ulang halaman.",
        _ => "Isian ini belum valid. Cek lagi ya.",
    }
    .to_string()
}

// ---------------------------------------------------------------- numbers, money, dates

pub struct Opt {
    pub value: String,
    pub label: String,
}

pub fn opt(value: &str, label: &str) -> Opt {
    Opt {
        value: value.to_string(),
        label: label.to_string(),
    }
}

pub fn fmt_money(site: &Site, v: i64) -> String {
    money::fmt(v, &site.currency, site.currency_exponent.max(0) as u32)
}

/// Thousands with dots: 1234567 -> "1.234.567".
pub fn fmt_int(v: i64) -> String {
    let neg = v < 0;
    let digits = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    if neg { format!("-{out}") } else { out }
}

/// Basis points to a short percent: 1250 -> "12,5%".
pub fn pct_label(bp: i64) -> String {
    format!("{}%", percent_input(bp))
}

/// Basis points to what a person types: 1000 -> "10", 1250 -> "12,5".
pub fn percent_input(bp: i64) -> String {
    let whole = bp / 100;
    let frac = bp % 100;
    if frac == 0 {
        whole.to_string()
    } else if frac % 10 == 0 {
        format!("{whole},{}", frac / 10)
    } else {
        format!("{whole},{frac:02}")
    }
}

/// "12,5" or "12.5" to basis points. At most 2 decimals, 0..=100.
pub fn parse_percent(raw: &str) -> Option<i64> {
    let s = raw.trim().trim_end_matches('%').trim().replace(',', ".");
    if s.is_empty() {
        return None;
    }
    let (w, f) = s.split_once('.').unwrap_or((&s, ""));
    if w.is_empty() && f.is_empty() {
        return None;
    }
    if !w.chars().all(|c| c.is_ascii_digit())
        || !f.chars().all(|c| c.is_ascii_digit())
        || f.len() > 2
    {
        return None;
    }
    let whole: i64 = if w.is_empty() { 0 } else { w.parse().ok()? };
    let frac: i64 = if f.is_empty() {
        0
    } else {
        format!("{f:0<2}").parse().ok()?
    };
    let bp = whole.checked_mul(100)?.checked_add(frac)?;
    (bp <= 10_000).then_some(bp)
}

/// "Rp 199.000", "199000" or "12,50" to minor units of the site currency.
pub fn parse_money(site: &Site, raw: &str) -> Option<i64> {
    let exp = site.currency_exponent.clamp(0, 6) as u32;
    let s: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .to_string();
    if s.is_empty() {
        return None;
    }
    if exp == 0 {
        let digits: String = s.chars().filter(|c| *c != '.' && *c != ',').collect();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) || digits.len() > 15 {
            return None;
        }
        return digits.parse().ok();
    }
    let s = s.replace(',', ".");
    let (w, f) = s.split_once('.').unwrap_or((&s, ""));
    if w.is_empty()
        || !w.chars().all(|c| c.is_ascii_digit())
        || !f.chars().all(|c| c.is_ascii_digit())
        || f.len() > exp as usize
        || w.len() > 12
    {
        return None;
    }
    let whole: i64 = w.parse().ok()?;
    let frac: i64 = if f.is_empty() {
        0
    } else {
        format!("{f:0<width$}", width = exp as usize).parse().ok()?
    };
    whole.checked_mul(10_i64.pow(exp))?.checked_add(frac)
}

/// Minor units to the plain number typed in a form field.
pub fn money_input(site: &Site, v: i64) -> String {
    let exp = site.currency_exponent.clamp(0, 6) as u32;
    if exp == 0 {
        v.to_string()
    } else {
        let d = 10_i64.pow(exp);
        format!("{},{:0w$}", v / d, v % d, w = exp as usize)
    }
}

/// Compact axis label: 1_500_000 -> "1,5jt".
pub fn compact(v: i64) -> String {
    let (div, unit) = if v >= 1_000_000_000 {
        (1_000_000_000.0, "M")
    } else if v >= 1_000_000 {
        (1_000_000.0, "jt")
    } else if v >= 1_000 {
        (1_000.0, "rb")
    } else {
        return v.to_string();
    };
    let x = v as f64 / div;
    let s = if (x - x.round()).abs() < 0.05 {
        format!("{}", x.round() as i64)
    } else {
        format!("{x:.1}").replace('.', ",")
    };
    format!("{s}{unit}")
}

fn zone(site: &Site) -> &str {
    if site.timezone.is_empty() {
        "Asia/Jakarta"
    } else {
        &site.timezone
    }
}

/// `datetime-local` text ("2026-12-06T10:00") in the site's time zone to unix seconds.
#[allow(clippy::result_unit_err)]
pub fn parse_local(site: &Site, raw: &str) -> Result<Option<i64>, ()> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let dt = ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| jiff::civil::DateTime::strptime(f, raw).ok())
        .ok_or(())?;
    let z = dt.in_tz(zone(site)).map_err(|_| ())?;
    Ok(Some(z.timestamp().as_second()))
}

/// Unix seconds to a `datetime-local` value in the site's time zone.
pub fn local_value(site: &Site, ts: Option<i64>) -> String {
    let Some(ts) = ts else {
        return String::new();
    };
    jiff::Timestamp::from_second(ts)
        .ok()
        .and_then(|t| t.in_tz(zone(site)).ok())
        .map(|z| z.strftime("%Y-%m-%dT%H:%M").to_string())
        .unwrap_or_default()
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
];

/// Short readable date in the site's time zone: "6 Des 2026, 10:00".
pub fn show_ts(site: &Site, ts: i64) -> String {
    let z = jiff::Timestamp::from_second(ts)
        .ok()
        .and_then(|t| t.in_tz(zone(site)).ok());
    match z {
        Some(z) => format!(
            "{} {} {}, {:02}:{:02}",
            z.day(),
            MONTHS[(z.month().clamp(1, 12) - 1) as usize],
            z.year(),
            z.hour(),
            z.minute()
        ),
        None => String::new(),
    }
}

/// RFC 3339 string from the engine to the short readable form.
pub fn show_rfc(site: &Site, s: &str) -> String {
    tular_core::time::parse_rfc3339(s)
        .map(|t| show_ts(site, t))
        .unwrap_or_default()
}

/// "2026-12-06" to "6 Des".
pub fn short_day(day: &str) -> String {
    let mut it = day.split('-');
    let (_, m, d) = (it.next(), it.next(), it.next());
    match (
        m.and_then(|m| m.parse::<usize>().ok()),
        d.and_then(|d| d.parse::<u32>().ok()),
    ) {
        (Some(m), Some(d)) if (1..=12).contains(&m) => format!("{d} {}", MONTHS[m - 1]),
        _ => day.to_string(),
    }
}

/// Percent-encode for a URL query value (spaces become %20, which wa.me wants).
pub fn url_enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Empty or whitespace-only input to `None`.
pub fn opt_str(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Parse an optional whole number field. `Err` = typed something that is not a number.
#[allow(clippy::result_unit_err)]
pub fn parse_opt_i64(s: &str) -> Result<Option<i64>, ()> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    t.replace('.', "").parse::<i64>().map(Some).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(exp: i64) -> Site {
        Site {
            id: "s".into(),
            account_id: "a".into(),
            slug: "x".into(),
            name: "X".into(),
            url: "https://x.test".into(),
            currency: "IDR".into(),
            currency_exponent: exp,
            timezone: "Asia/Jakarta".into(),
            allowed_origins: vec![],
            branding: true,
            created_at: 0,
            archived_at: None,
        }
    }

    #[test]
    fn percent_round_trip() {
        assert_eq!(parse_percent("10"), Some(1000));
        assert_eq!(parse_percent("12,5"), Some(1250));
        assert_eq!(parse_percent("12.25%"), Some(1225));
        assert_eq!(parse_percent("101"), None);
        assert_eq!(parse_percent("abc"), None);
        assert_eq!(parse_percent(""), None);
        assert_eq!(percent_input(1250), "12,5");
        assert_eq!(percent_input(1000), "10");
        assert_eq!(percent_input(1225), "12,25");
    }

    #[test]
    fn money_parse() {
        let s = site(0);
        assert_eq!(parse_money(&s, "Rp 199.000"), Some(199_000));
        assert_eq!(parse_money(&s, "199000"), Some(199_000));
        assert_eq!(parse_money(&s, "12x"), None);
        assert_eq!(parse_money(&s, ""), None);
        let u = site(2);
        assert_eq!(parse_money(&u, "12,5"), Some(1250));
        assert_eq!(money_input(&u, 1250), "12,50");
    }

    #[test]
    fn local_time_round_trip() {
        let s = site(0);
        let ts = parse_local(&s, "2026-12-06T10:00").unwrap().unwrap();
        // 10:00 in Jakarta (UTC+7) is 03:00 UTC.
        assert_eq!(tular_core::time::to_rfc3339(ts), "2026-12-06T03:00:00Z");
        assert_eq!(local_value(&s, Some(ts)), "2026-12-06T10:00");
        assert_eq!(parse_local(&s, "").unwrap(), None);
        assert!(parse_local(&s, "kemarin").is_err());
    }

    #[test]
    fn compact_labels() {
        assert_eq!(compact(1_500_000), "1,5jt");
        assert_eq!(compact(200_000), "200rb");
        assert_eq!(compact(999), "999");
        assert_eq!(fmt_int(1_234_567), "1.234.567");
        assert_eq!(url_enc("a b&c"), "a%20b%26c");
    }
}
