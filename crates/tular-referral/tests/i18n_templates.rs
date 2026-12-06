//! Default message templates in both languages and the English variable aliases.
use tular_core::Locale;
use tular_referral::*;

const ALL: [(&str, &str, &str); 11] = [
    ("nama", "name", "Siti"),
    ("produk", "product", "Kelas A"),
    ("situs", "site", "Toko B"),
    ("link", "link", "https://x/r/s/SITI1"),
    ("kode", "code", "SITI1"),
    ("diskon_teman", "friend_discount", "10%"),
    ("komisi", "commission", "20%"),
    ("portal", "portal", "https://x/a/tok"),
    ("sisa_slot", "slots_left", "7"),
    ("jumlah", "amount", "Rp1.000"),
    ("jumlah_ajak", "referred_count", "3"),
];

fn vars(english: bool) -> Vars {
    ALL.iter()
        .map(|(id, en, v)| ((if english { *en } else { *id }).to_string(), v.to_string()))
        .collect()
}

fn no_braces_left(s: &str) {
    assert!(
        !s.contains('{') && !s.contains('}'),
        "unrendered variable in {s:?}"
    );
}

#[test]
fn default_en_templates_render_every_variable() {
    for kind in TemplateKind::ALL {
        let t = templates::defaults_for(Locale::En, kind);
        assert!(t.is_default && t.enabled);
        assert!(!t.body.contains('\u{2014}') && !t.body.contains('\u{2013}'));
        assert!(!t.subject.contains('\u{2014}') && !t.subject.contains('\u{2013}'));
        // English names, filled from either naming.
        for english in [true, false] {
            let r = templates::render_template(&t, &vars(english), false);
            no_braces_left(&r.subject);
            no_braces_left(&r.body);
        }
    }
    let share = templates::defaults_for(Locale::En, TemplateKind::Share);
    assert_eq!(
        share.body,
        "I just joined {product} and it is genuinely useful. Use this link to get {friend_discount} off: {link}"
    );
    let r = templates::render_template(&share, &vars(false), false);
    assert_eq!(
        r.body,
        "I just joined Kelas A and it is genuinely useful. Use this link to get 10% off: https://x/r/s/SITI1"
    );
    // Reminder keeps its 72 hour delay.
    assert_eq!(
        templates::defaults_for(Locale::En, TemplateKind::ReminderEmail).delay_hours,
        72
    );
}

#[test]
fn indonesian_defaults_accept_english_aliases_and_stay_as_they_were() {
    let share = templates::defaults(TemplateKind::Share);
    assert_eq!(
        share.body,
        "Aku baru ikut {produk} dan beneran kepake. Pakai link ini biar kamu dapet diskon {diskon_teman}: {link}"
    );
    for kind in TemplateKind::ALL {
        let t = templates::defaults_for(Locale::Id, kind);
        let r = templates::render_template(&t, &vars(true), false);
        no_braces_left(&r.subject);
        no_braces_left(&r.body);
    }
    // A custom template can mix both namings.
    let mixed = Template {
        kind: TemplateKind::Share,
        subject: String::new(),
        body: "{nama} / {name} / {friend_discount} / {diskon_teman}".into(),
        enabled: true,
        delay_hours: 0,
        is_default: false,
    };
    let r = templates::render_template(&mixed, &vars(false), false);
    assert_eq!(r.body, "Siti / Siti / 10% / 10%");
}

#[test]
fn rate_text_follows_the_site_language() {
    assert_eq!(
        templates::rate_text(Locale::Id, "percent", 1250, "IDR", 0),
        "12,5%"
    );
    assert_eq!(
        templates::rate_text(Locale::En, "percent", 1250, "IDR", 0),
        "12.5%"
    );
    assert_eq!(
        templates::rate_text(Locale::En, "fixed", 1250, "USD", 2),
        "$12.50"
    );
    assert_eq!(
        templates::rate_text(Locale::En, "fixed", 50_000, "IDR", 0),
        "Rp50.000"
    );
}

#[test]
fn email_footers_are_localised() {
    assert!(templates::email_footer(Locale::Id).contains("Dikirim lewat Tular"));
    assert!(templates::email_footer(Locale::En).contains("Sent with Tular"));
}
