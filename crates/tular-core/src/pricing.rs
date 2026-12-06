//! Display prices and per-plan feature lists (single source of truth, Brian 6 Dec 2026).
//!
//! Prices are display only: checkout is manual (WhatsApp or email) until phase 2.
//! Feature texts live in `locales/*/pricing.json` under `pricing.feature.*`.

use crate::{
    Locale, Plan,
    i18n::{self, Tr},
    limits,
};

/// Currency a price list is shown in: IDR on the Indonesian site, USD on the English one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Idr,
    Usd,
}

impl Currency {
    pub fn for_locale(l: Locale) -> Currency {
        match l {
            Locale::Id => Currency::Idr,
            Locale::En => Currency::Usd,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Currency::Idr => "IDR",
            Currency::Usd => "USD",
        }
    }

    pub fn exponent(&self) -> u32 {
        match self {
            Currency::Idr => 0,
            Currency::Usd => 2,
        }
    }
}

/// Monthly price in minor units (IDR exponent 0, USD cents).
pub fn monthly_minor(plan: Plan, cur: Currency) -> i64 {
    match (plan, cur) {
        (Plan::Free | Plan::Selfhost, _) => 0,
        (Plan::Pro, Currency::Idr) => 19_000,
        (Plan::Business, Currency::Idr) => 49_000,
        (Plan::Pro, Currency::Usd) => 500,
        (Plan::Business, Currency::Usd) => 1500,
    }
}

/// `Rp19.000` / `$5`; free plans show the word for free (`pricing.free`).
pub fn price_label(locale: Locale, plan: Plan) -> String {
    let cur = Currency::for_locale(locale);
    let minor = monthly_minor(plan, cur);
    if minor == 0 {
        return i18n::t(locale, "pricing.free").to_string();
    }
    i18n::fmt_money(locale, minor, cur.code(), cur.exponent())
}

/// `Rp19.000 per bulan` / `$5 per month`; free plans: just the free label.
pub fn price_per_month(locale: Locale, plan: Plan) -> String {
    if monthly_minor(plan, Currency::for_locale(locale)) == 0 {
        return price_label(locale, plan);
    }
    format!(
        "{} {}",
        price_label(locale, plan),
        i18n::t(locale, "common.per_month")
    )
}

/// Plan name as shown to people (`Free`/`Gratis` differ by language).
pub fn plan_name(locale: Locale, plan: Plan) -> &'static str {
    i18n::t(
        locale,
        match plan {
            Plan::Free => "pricing.plan.free",
            Plan::Pro => "pricing.plan.pro",
            Plan::Business => "pricing.plan.business",
            Plan::Selfhost => "pricing.plan.selfhost",
        },
    )
}

/// One line of a plan's feature list. `key` is an i18n key; `n` fills `{n}` when present.
/// `soon` features are announced, not shipped yet ("segera" / "coming soon").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub key: &'static str,
    pub n: Option<i64>,
    pub soon: bool,
}

impl Feature {
    pub fn render(&self, locale: Locale) -> String {
        let mut s = match self.n {
            Some(n) => i18n::tf(locale, self.key, &[("n", &i18n::fmt_int(locale, n))]),
            None => i18n::t(locale, self.key).to_string(),
        };
        if self.soon {
            s.push_str(" (");
            s.push_str(i18n::t(locale, "pricing.soon"));
            s.push(')');
        }
        s
    }
}

fn f(key: &'static str, n: Option<i64>) -> Feature {
    Feature {
        key,
        n,
        soon: false,
    }
}

fn soon(key: &'static str) -> Feature {
    Feature {
        key,
        n: None,
        soon: true,
    }
}

/// Feature list of a plan; counts come from `limits::for_plan` so the two never drift apart.
pub fn features(plan: Plan) -> Vec<Feature> {
    let l = limits::for_plan(plan);
    let mut v = Vec::new();
    match l.sites {
        Some(1) => v.push(f("pricing.feature.site_one", None)),
        Some(n) => v.push(f("pricing.feature.sites", Some(n))),
        None => v.push(f("pricing.feature.sites_unlimited", None)),
    }
    match l.active_promos {
        Some(n) => v.push(f("pricing.feature.promos", Some(n))),
        None => v.push(f("pricing.feature.promos_unlimited", None)),
    }
    match l.conversions_per_month {
        Some(n) => v.push(f("pricing.feature.conversions", Some(n))),
        None => v.push(f("pricing.feature.conversions_unlimited", None)),
    }
    match l.emails_per_month {
        Some(n) => v.push(f("pricing.feature.emails", Some(n))),
        None => v.push(f("pricing.feature.emails_unlimited", None)),
    }
    v.push(f("pricing.feature.own_smtp", None));
    if l.remove_branding {
        v.push(f("pricing.feature.branding_removable", None));
    } else {
        v.push(f("pricing.feature.branding_on", None));
    }
    if l.bulk_codes && plan != Plan::Selfhost {
        v.push(f("pricing.feature.bulk_codes", None));
    }
    if l.csv_export && plan != Plan::Selfhost {
        v.push(f("pricing.feature.csv_export", None));
    }
    if plan == Plan::Business {
        v.push(f("pricing.feature.everything_pro", None));
        v.push(soon("pricing.feature.team"));
        v.push(soon("pricing.feature.auto_payouts"));
        v.push(soon("pricing.feature.wa_official"));
        v.push(soon("pricing.feature.custom_domain"));
    }
    v
}

/// Rendered feature list for templates: `pricing::feature_lines(tr, Plan::Pro)`.
pub fn feature_lines(tr: &Tr, plan: Plan) -> Vec<String> {
    features(plan)
        .iter()
        .map(|x| x.render(tr.locale()))
        .collect()
}

/// Upgrade link for the plan CTA. Indonesian pages: WhatsApp with a prefilled message.
/// English pages: `mailto:` to `upgrade_email`, falling back to WhatsApp when unset.
/// Empty string when no contact is configured.
pub fn upgrade_url(
    locale: Locale,
    upgrade_wa: &str,
    upgrade_email: &str,
    account_email: &str,
    plan: Plan,
) -> String {
    let plan_name = plan_name(locale, plan);
    let text = i18n::tf(
        locale,
        "pricing.upgrade_message",
        &[("plan", plan_name), ("email", account_email)],
    );
    let wa = || {
        if upgrade_wa.is_empty() {
            String::new()
        } else {
            format!("https://wa.me/{upgrade_wa}?text={}", enc(&text))
        }
    };
    if locale == Locale::En && !upgrade_email.is_empty() {
        let subject = i18n::tf(locale, "pricing.upgrade_subject", &[("plan", plan_name)]);
        return format!(
            "mailto:{upgrade_email}?subject={}&body={}",
            enc(&subject),
            enc(&text)
        );
    }
    wa()
}

fn enc(s: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices() {
        assert_eq!(price_label(Locale::Id, Plan::Pro), "Rp19.000");
        assert_eq!(price_label(Locale::Id, Plan::Business), "Rp49.000");
        assert_eq!(price_label(Locale::En, Plan::Pro), "$5");
        assert_eq!(price_label(Locale::En, Plan::Business), "$15");
        assert_eq!(price_label(Locale::Id, Plan::Free), "Gratis");
        assert_eq!(price_label(Locale::En, Plan::Free), "Free");
        assert_eq!(price_per_month(Locale::Id, Plan::Pro), "Rp19.000 per bulan");
        assert_eq!(price_per_month(Locale::En, Plan::Pro), "$5 per month");
    }

    #[test]
    fn feature_lists() {
        let en = |p| {
            features(p)
                .iter()
                .map(|x| x.render(Locale::En))
                .collect::<Vec<_>>()
        };
        let free = en(Plan::Free);
        assert!(free.iter().any(|l| l.contains("1 site")));
        assert!(free.iter().any(|l| l.contains("200")));
        assert!(free.iter().any(|l| l.contains("100")));
        let biz = en(Plan::Business);
        assert!(biz.iter().any(|l| l.contains("20,000")));
        assert_eq!(biz.iter().filter(|l| l.contains("coming soon")).count(), 4);
        let pro_id: Vec<_> = features(Plan::Pro)
            .iter()
            .map(|x| x.render(Locale::Id))
            .collect();
        assert!(pro_id.iter().any(|l| l.contains("2.000")));
        // Every key resolves in both languages.
        for p in [Plan::Free, Plan::Pro, Plan::Business, Plan::Selfhost] {
            for ft in features(p) {
                for l in Locale::ALL {
                    assert_ne!(i18n::t(l, ft.key), ft.key, "{}", ft.key);
                }
            }
        }
    }

    #[test]
    fn upgrade_links() {
        let id = upgrade_url(Locale::Id, "628123", "x@y.com", "a@b.com", Plan::Pro);
        assert!(id.starts_with("https://wa.me/628123?text="));
        let en = upgrade_url(Locale::En, "628123", "x@y.com", "a@b.com", Plan::Pro);
        assert!(en.starts_with("mailto:x@y.com?subject="));
        let fallback = upgrade_url(Locale::En, "628123", "", "a@b.com", Plan::Pro);
        assert!(fallback.starts_with("https://wa.me/628123"));
        assert_eq!(upgrade_url(Locale::En, "", "", "a@b.com", Plan::Pro), "");
    }
}
