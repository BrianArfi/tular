//! Internationalisation foundation: locale, flat-key catalogs, formatting.
//!
//! Catalogs live in `locales/{id,en}/<namespace>.json` as flat `"key": "value"` objects and are
//! embedded with `include_str!`. Add a namespace by creating both files and listing them in
//! [`FILES`]. See `docs/I18N.md`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};
use utoipa::ToSchema;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Default,
    Serialize,
    Deserialize,
    ToSchema,
    JsonSchema,
    sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[sqlx(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    Id,
    En,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::Id, Locale::En];

    pub fn as_str(&self) -> &'static str {
        match self {
            Locale::Id => "id",
            Locale::En => "en",
        }
    }

    /// Native name, for language pickers.
    pub fn label(&self) -> &'static str {
        match self {
            Locale::Id => "Bahasa Indonesia",
            Locale::En => "English",
        }
    }

    /// Picks the locale from an `Accept-Language` header: English unless Indonesian or Malay
    /// ranks first among the languages we know. Unknown languages are skipped; no header = English.
    pub fn negotiate(accept_language: Option<&str>) -> Locale {
        let Some(h) = accept_language else {
            return Locale::En;
        };
        let mut ranked: Vec<(f32, usize, String)> = Vec::new();
        for (i, part) in h.split(',').enumerate() {
            let mut it = part.split(';');
            let tag = it.next().unwrap_or("").trim().to_ascii_lowercase();
            if tag.is_empty() {
                continue;
            }
            let q = it
                .filter_map(|p| p.trim().strip_prefix("q="))
                .find_map(|v| v.trim().parse::<f32>().ok())
                .unwrap_or(1.0);
            if q <= 0.0 {
                continue;
            }
            ranked.push((q, i, tag));
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, _, tag) in ranked {
            let primary = tag.split('-').next().unwrap_or("");
            match primary {
                "id" | "in" | "ms" => return Locale::Id,
                "en" => return Locale::En,
                _ => {}
            }
        }
        Locale::En
    }

    /// `"id"` or `"en"` (case and region tolerant, e.g. `id-ID`). Anything else is `None`.
    pub fn parse(s: &str) -> Option<Locale> {
        match s.trim().to_ascii_lowercase().split(['-', '_']).next() {
            Some("id") => Some(Locale::Id),
            Some("en") => Some(Locale::En),
            _ => None,
        }
    }
}

impl std::str::FromStr for Locale {
    type Err = crate::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Locale::parse(s).ok_or_else(|| {
            crate::invalid(
                "locale",
                "invalid_locale",
                "locale must be \"id\" or \"en\"",
            )
        })
    }
}

macro_rules! ns {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../locales/id/", $name, ".json")),
            include_str!(concat!("../locales/en/", $name, ".json")),
        )
    };
}

/// (namespace, id json, en json). Add new namespaces here.
pub const FILES: &[(&str, &str, &str)] = &[
    ns!("common"),
    ns!("settings"),
    ns!("account"),
    ns!("pricing"),
    ns!("panel"),
    ns!("admin"),
    ns!("auth"),
    ns!("onboarding"),
    ns!("portal"),
    ns!("email"),
    ns!("widget"),
    ns!("landing"),
    ns!("blog"),
];

type Catalog = HashMap<String, &'static str>;

static CATALOGS: LazyLock<[Catalog; 2]> = LazyLock::new(|| {
    let mut id = Catalog::new();
    let mut en = Catalog::new();
    for (name, jid, jen) in FILES {
        for (target, raw, lang) in [(&mut id, jid, "id"), (&mut en, jen, "en")] {
            match serde_json::from_str::<HashMap<String, String>>(raw) {
                Ok(map) => {
                    for (k, v) in map {
                        // Leaked once at startup: catalogs live for the whole process.
                        target.insert(k, Box::leak(v.into_boxed_str()));
                    }
                }
                Err(e) => tracing::error!("locales/{lang}/{name}.json is invalid: {e}"),
            }
        }
    }
    [id, en]
});

static MISSING: LazyLock<Mutex<HashSet<(Locale, String)>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn catalog(l: Locale) -> &'static Catalog {
    match l {
        Locale::Id => &CATALOGS[0],
        Locale::En => &CATALOGS[1],
    }
}

/// All keys of one locale (used by tests and tooling).
pub fn keys(l: Locale) -> Vec<&'static str> {
    let mut v: Vec<&str> = catalog(l).keys().map(|k| k.as_str()).collect();
    v.sort_unstable();
    v
}

/// Translate `key`. A key missing in `locale` falls back to Indonesian, then to the key itself.
/// The first miss per (locale, key) is logged at debug level.
pub fn t(locale: Locale, key: &str) -> &str {
    if let Some(v) = catalog(locale).get(key) {
        return v;
    }
    let found = (locale != Locale::Id)
        .then(|| catalog(Locale::Id).get(key))
        .flatten();
    let first = MISSING
        .lock()
        .map(|mut s| s.insert((locale, key.to_string())))
        .unwrap_or(false);
    if first {
        tracing::debug!(locale = locale.as_str(), key, "missing i18n key");
    }
    found.copied().unwrap_or(key)
}

/// Translate and replace `{name}` placeholders in one pass (values are never re-scanned).
/// A placeholder with no matching argument is left as written.
pub fn tf(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    interpolate(t(locale, key), args)
}

fn interpolate(tpl: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => {
                let name = &after[..j];
                match args.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

const MONTHS_ID: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des",
];
const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn civil(ts: i64, tz: &str) -> jiff::civil::DateTime {
    let t = jiff::Timestamp::from_second(ts).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let zone = jiff::tz::TimeZone::get(tz.trim()).unwrap_or(jiff::tz::TimeZone::UTC);
    zone.to_datetime(t)
}

/// `6 Des 2026` (id) or `6 Dec 2026` (en), in the given IANA timezone (UTC when unknown).
pub fn fmt_date(locale: Locale, ts: i64, tz: &str) -> String {
    let z = civil(ts, tz);
    let months = match locale {
        Locale::Id => &MONTHS_ID,
        Locale::En => &MONTHS_EN,
    };
    format!(
        "{} {} {}",
        z.day(),
        months[(z.month().clamp(1, 12) - 1) as usize],
        z.year()
    )
}

/// `6 Des 2026, 14:05` (id) or `6 Dec 2026, 14:05` (en).
pub fn fmt_datetime(locale: Locale, ts: i64, tz: &str) -> String {
    let z = civil(ts, tz);
    format!(
        "{}, {:02}:{:02}",
        fmt_date(locale, ts, tz),
        z.hour(),
        z.minute()
    )
}

/// Integer with thousands separators: `1.234.567` (id) or `1,234,567` (en).
pub fn fmt_int(locale: Locale, n: i64) -> String {
    let sep = match locale {
        Locale::Id => '.',
        Locale::En => ',',
    };
    let digits = n.unsigned_abs().to_string();
    let len = digits.len();
    let mut out = String::new();
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Money for display. IDR is always `Rp199.000` (both locales). USD is `$5` or `$12.50`.
/// Other currencies fall back to `crate::money::fmt`.
pub fn fmt_money(locale: Locale, amount: i64, currency: &str, exponent: u32) -> String {
    if currency.eq_ignore_ascii_case("USD") {
        let scale = 10i64.pow(exponent.min(9));
        let sign = if amount < 0 { "-" } else { "" };
        let abs = amount.abs();
        let (int, frac) = (abs / scale, abs % scale);
        let mut s = format!("{sign}${}", fmt_int(Locale::En, int));
        if exponent > 0 && frac != 0 {
            s.push_str(&format!(".{:0w$}", frac, w = exponent as usize));
        }
        let _ = locale;
        return s;
    }
    crate::money::fmt(amount, currency, exponent)
}

/// Translator handle for templates: `{{ tr.t("panel.nav.promos") }}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tr {
    pub locale: Locale,
}

impl Tr {
    pub fn new(locale: Locale) -> Self {
        Tr { locale }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// `"id"` or `"en"`, for `<html lang>`.
    pub fn lang(&self) -> &'static str {
        self.locale.as_str()
    }

    pub fn is_en(&self) -> bool {
        self.locale == Locale::En
    }

    pub fn t(&self, key: &str) -> String {
        t(self.locale, key).to_string()
    }

    pub fn tf(&self, key: &str, args: &[(&str, &str)]) -> String {
        tf(self.locale, key, args)
    }

    /// One placeholder (templates cannot build slices): `tr.tf1("k", "n", x)`.
    pub fn tf1(&self, key: &str, name: &str, value: &str) -> String {
        tf(self.locale, key, &[(name, value)])
    }

    pub fn tf2(&self, key: &str, n1: &str, v1: &str, n2: &str, v2: &str) -> String {
        tf(self.locale, key, &[(n1, v1), (n2, v2)])
    }

    pub fn int(&self, n: i64) -> String {
        fmt_int(self.locale, n)
    }

    pub fn date(&self, ts: i64, tz: &str) -> String {
        fmt_date(self.locale, ts, tz)
    }

    pub fn datetime(&self, ts: i64, tz: &str) -> String {
        fmt_datetime(self.locale, ts, tz)
    }

    pub fn money(&self, amount: i64, currency: &str, exponent: u32) -> String {
        fmt_money(self.locale, amount, currency, exponent)
    }
}

impl From<Locale> for Tr {
    fn from(locale: Locale) -> Self {
        Tr { locale }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> HashMap<String, String> {
        serde_json::from_str(raw).expect("valid flat json")
    }

    #[test]
    fn negotiate() {
        assert_eq!(Locale::negotiate(None), Locale::En);
        assert_eq!(Locale::negotiate(Some("")), Locale::En);
        assert_eq!(Locale::negotiate(Some("en-US,en;q=0.9")), Locale::En);
        assert_eq!(
            Locale::negotiate(Some("id-ID,id;q=0.9,en;q=0.8")),
            Locale::Id
        );
        assert_eq!(Locale::negotiate(Some("ms-MY")), Locale::Id);
        assert_eq!(Locale::negotiate(Some("en;q=0.5, id;q=0.9")), Locale::Id);
        assert_eq!(Locale::negotiate(Some("id;q=0.3, en;q=0.9")), Locale::En);
        assert_eq!(Locale::negotiate(Some("fr-FR, id;q=0.5")), Locale::Id);
        assert_eq!(Locale::negotiate(Some("fr, de")), Locale::En);
        assert_eq!(Locale::negotiate(Some("id;q=0, en")), Locale::En);
        assert_eq!(Locale::negotiate(Some("*")), Locale::En);
    }

    #[test]
    fn parse_and_serde() {
        assert_eq!(Locale::parse("ID-id"), Some(Locale::Id));
        assert_eq!(Locale::parse("en_US"), Some(Locale::En));
        assert_eq!(Locale::parse("xx"), None);
        assert_eq!(serde_json::to_string(&Locale::En).unwrap(), "\"en\"");
        assert_eq!(
            serde_json::from_str::<Locale>("\"id\"").unwrap(),
            Locale::Id
        );
    }

    #[test]
    fn translate_and_fallback() {
        assert_eq!(t(Locale::Id, "common.save"), "Simpan");
        assert_eq!(t(Locale::En, "common.save"), "Save");
        assert_eq!(t(Locale::En, "no.such.key"), "no.such.key");
        assert_eq!(Tr::new(Locale::En).t("common.cancel"), "Cancel");
    }

    #[test]
    fn interpolation() {
        assert_eq!(
            interpolate("Halo {name}, {n} item", &[("name", "Rina"), ("n", "3")]),
            "Halo Rina, 3 item"
        );
        // Values are not re-scanned; unknown placeholders and stray braces stay.
        assert_eq!(
            interpolate("{a} {b} {c", &[("a", "{b}"), ("b", "x")]),
            "{b} x {c"
        );
        assert_eq!(interpolate("{zzz}", &[]), "{zzz}");
        assert_eq!(
            tf(Locale::En, "common.of", &[("a", "2"), ("b", "5")]),
            "2 of 5"
        );
        assert_eq!(Tr::new(Locale::Id).tf1("common.of", "a", "2"), "2 dari {b}");
    }

    #[test]
    fn formatting() {
        // 2026-12-06 17:30 UTC = 2026-12-07 00:30 in Jakarta.
        let ts = 1_796_578_200;
        assert_eq!(fmt_date(Locale::Id, ts, "UTC"), "6 Des 2026");
        assert_eq!(fmt_date(Locale::En, ts, "UTC"), "6 Dec 2026");
        assert_eq!(fmt_date(Locale::En, ts, "Asia/Jakarta"), "7 Dec 2026");
        assert_eq!(
            fmt_datetime(Locale::Id, ts, "Asia/Jakarta"),
            "7 Des 2026, 00:30"
        );
        assert_eq!(fmt_date(Locale::En, ts, "Not/AZone"), "6 Dec 2026");
        assert_eq!(fmt_int(Locale::Id, 1_234_567), "1.234.567");
        assert_eq!(fmt_int(Locale::En, 1_234_567), "1,234,567");
        assert_eq!(fmt_int(Locale::En, -999), "-999");
        assert_eq!(fmt_money(Locale::Id, 199_000, "IDR", 0), "Rp199.000");
        assert_eq!(fmt_money(Locale::En, 199_000, "IDR", 0), "Rp199.000");
        assert_eq!(fmt_money(Locale::En, 500, "USD", 2), "$5");
        assert_eq!(fmt_money(Locale::En, 1250, "USD", 2), "$12.50");
        assert_eq!(fmt_money(Locale::En, 1_500_000, "USD", 2), "$15,000");
    }

    #[test]
    fn catalogs_have_parity_and_no_empty_values() {
        let mut seen: HashMap<String, &str> = HashMap::new();
        for (name, jid, jen) in FILES {
            let (id, en) = (parse(jid), parse(jen));
            for (k, v) in id.iter().chain(en.iter()) {
                assert!(!v.trim().is_empty(), "{name}: empty value for {k}");
                assert!(
                    !v.contains('\u{2014}') && !v.contains('\u{2013}'),
                    "{name}: dash character in {k}"
                );
            }
            for k in id.keys() {
                assert!(en.contains_key(k), "{name}: {k} missing in en");
            }
            for k in en.keys() {
                assert!(id.contains_key(k), "{name}: {k} missing in id");
                if let Some(other) = seen.insert(k.clone(), name) {
                    panic!("key {k} defined in both {other} and {name}");
                }
            }
            // Placeholders must match between languages.
            for (k, v) in &id {
                let ph = |s: &str| {
                    let mut p: Vec<String> = s
                        .split('{')
                        .skip(1)
                        .filter_map(|x| x.split('}').next())
                        .map(str::to_string)
                        .collect();
                    p.sort();
                    p
                };
                assert_eq!(ph(v), ph(&en[k]), "{name}: placeholders differ for {k}");
            }
        }
        assert_eq!(keys(Locale::Id), keys(Locale::En));
    }
}
