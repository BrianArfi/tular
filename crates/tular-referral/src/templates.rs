use crate::types::*;
use sqlx::SqliteExecutor;
use tular_core::{Account, Config, Db, Result, Site, SiteCtx, invalid, limits, money, time};

const MAX_SUBJECT: usize = 300;
const MAX_BODY: usize = 10_000;

#[derive(Debug, sqlx::FromRow)]
struct TplRow {
    kind: TemplateKind,
    subject: String,
    body: String,
    enabled: bool,
    delay_hours: i64,
}

impl From<TplRow> for Template {
    fn from(r: TplRow) -> Self {
        Template {
            kind: r.kind,
            subject: r.subject,
            body: r.body,
            enabled: r.enabled,
            delay_hours: r.delay_hours,
            is_default: false,
        }
    }
}

/// Built-in template (Indonesian, neutral "kamu", no dashes).
pub fn defaults(kind: TemplateKind) -> Template {
    let (subject, body, delay_hours) = match kind {
        TemplateKind::Share => (
            "",
            "Aku baru ikut {produk} dan beneran kepake. Pakai link ini biar kamu dapat diskon {diskon_teman}: {link}",
            0,
        ),
        TemplateKind::ThankYouEmail => (
            "Makasih udah beli {produk}, ini link ajak teman kamu",
            "Halo {nama},\n\nMakasih udah beli {produk}. Ini link khusus buat kamu: {link}\n\nTeman kamu dapat diskon {diskon_teman}, kamu dapat komisi {komisi} tiap ada yang beli lewat link ini.\n\nLihat hasil ajakan dan komisi kamu: {portal}\n\nSampai ketemu lagi,\n{situs}",
            0,
        ),
        TemplateKind::ReminderEmail => (
            "Ada teman yang butuh {produk} juga?",
            "Halo {nama},\n\nKalau {produk} udah kepake buat kamu, mungkin ada teman yang lagi cari hal yang sama. Bagikan ilmunya lewat link kamu: {link}\n\nSejauh ini udah {jumlah_ajak} orang yang kamu ajak.\n\nTerima kasih,\n{situs}",
            72,
        ),
        TemplateKind::PayoutPaidEmail => (
            "Komisi {jumlah} udah dibayar",
            "Halo {nama},\n\nKomisi kamu sebesar {jumlah} udah kami bayarkan. Cek rekening atau e-wallet kamu ya.\n\nTerima kasih udah ikut ajak teman ke {situs}.",
            0,
        ),
        TemplateKind::PortalLinkEmail => (
            "Link portal affiliate kamu di {situs}",
            "Halo {nama},\n\nIni link portal affiliate kamu: {portal}\n\nLink lama udah nggak berlaku. Jangan bagikan link ini ke siapa pun.\n\n{situs}",
            0,
        ),
    };
    Template {
        kind,
        subject: subject.to_string(),
        body: body.to_string(),
        enabled: true,
        delay_hours,
        is_default: true,
    }
}

/// Stored override of a site or the default.
pub(crate) async fn load_template<'e, E: SqliteExecutor<'e>>(
    ex: E,
    site_id: &str,
    kind: TemplateKind,
) -> Result<Template> {
    let row = sqlx::query_as::<_, TplRow>(
        "SELECT kind, subject, body, enabled, delay_hours FROM message_templates WHERE site_id = ? AND kind = ?",
    )
    .bind(site_id)
    .bind(kind)
    .fetch_optional(ex)
    .await?;
    Ok(row.map(Template::from).unwrap_or_else(|| defaults(kind)))
}

/// Single pass `{var}` replacement: unknown variables stay as written and substituted
/// values are never expanded again.
fn substitute(src: &str, vars: &Vars) -> String {
    let mut out = String::with_capacity(src.len() + 32);
    let mut rest = src;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end) if !after[..end].contains('{') => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push('{');
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Pure rendering. Lines that mention `{portal}` are dropped when no portal is known.
pub(crate) fn render_template(tpl: &Template, vars: &Vars, branding: bool) -> Rendered {
    let no_portal = vars.get("portal").is_none_or(|v| v.is_empty());
    let body_src = if no_portal && tpl.body.contains("{portal}") {
        let kept: Vec<&str> = tpl
            .body
            .lines()
            .filter(|l| !l.contains("{portal}"))
            .collect();
        let joined = kept.join("\n");
        // collapse the blank line left behind
        joined.replace("\n\n\n", "\n\n")
    } else {
        tpl.body.clone()
    };
    let mut body = substitute(&body_src, vars);
    if tpl.kind == TemplateKind::Share && branding {
        body.push_str("\n\nvia tular.brianarfi.com");
    }
    Rendered {
        subject: substitute(&tpl.subject, vars),
        body,
    }
}

pub async fn list(db: &Db, ctx: &SiteCtx) -> Result<Vec<Template>> {
    let rows = sqlx::query_as::<_, TplRow>(
        "SELECT kind, subject, body, enabled, delay_hours FROM message_templates WHERE site_id = ?",
    )
    .bind(&ctx.site.id)
    .fetch_all(&db.read)
    .await?;
    Ok(TemplateKind::ALL
        .iter()
        .map(|k| {
            rows.iter()
                .find(|r| r.kind == *k)
                .map(|r| Template {
                    kind: r.kind,
                    subject: r.subject.clone(),
                    body: r.body.clone(),
                    enabled: r.enabled,
                    delay_hours: r.delay_hours,
                    is_default: false,
                })
                .unwrap_or_else(|| defaults(*k))
        })
        .collect())
}

fn apply(mut t: Template, input: &TemplateInput) -> Result<Template> {
    if let Some(s) = &input.subject {
        if s.chars().count() > MAX_SUBJECT {
            return Err(invalid("subject", "too_long", "subject is too long"));
        }
        t.subject = s.clone();
    }
    if let Some(b) = &input.body {
        if b.trim().is_empty() {
            return Err(invalid("body", "empty_body", "body must not be empty"));
        }
        if b.chars().count() > MAX_BODY {
            return Err(invalid("body", "too_long", "body is too long"));
        }
        t.body = b.clone();
    }
    if let Some(e) = input.enabled {
        t.enabled = e;
    }
    if let Some(d) = input.delay_hours {
        if !(0..=8760).contains(&d) {
            return Err(invalid(
                "delay_hours",
                "invalid_delay",
                "delay_hours must be 0 to 8760",
            ));
        }
        t.delay_hours = d;
    }
    t.is_default = false;
    Ok(t)
}

pub async fn upsert(
    db: &Db,
    ctx: &SiteCtx,
    kind: TemplateKind,
    input: TemplateInput,
) -> Result<Template> {
    let current = load_template(&db.read, &ctx.site.id, kind).await?;
    let t = apply(current, &input)?;
    sqlx::query(
        "INSERT INTO message_templates (id, site_id, kind, subject, body, enabled, delay_hours, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (site_id, kind) DO UPDATE SET
           subject = excluded.subject, body = excluded.body, enabled = excluded.enabled,
           delay_hours = excluded.delay_hours, updated_at = excluded.updated_at",
    )
    .bind(tular_core::ids::new_id("tpl"))
    .bind(&ctx.site.id)
    .bind(kind)
    .bind(&t.subject)
    .bind(&t.body)
    .bind(t.enabled)
    .bind(t.delay_hours)
    .bind(time::now())
    .execute(&db.write)
    .await?;
    Ok(t)
}

/// Delete the override: back to the default.
pub async fn reset(db: &Db, ctx: &SiteCtx, kind: TemplateKind) -> Result<()> {
    sqlx::query("DELETE FROM message_templates WHERE site_id = ? AND kind = ?")
        .bind(&ctx.site.id)
        .bind(kind)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// Plain `{var}` replacement; unknown vars are left as-is. Appends the branding line to
/// `share` when `limits::branding_on` (the footer for emails is added by the worker).
pub async fn render(
    db: &Db,
    cfg: &Config,
    site: &Site,
    account: &Account,
    kind: TemplateKind,
    vars: &Vars,
) -> Result<Rendered> {
    let tpl = load_template(&db.read, &site.id, kind).await?;
    Ok(render_template(
        &tpl,
        vars,
        limits::branding_on(cfg, account, site),
    ))
}

pub async fn preview(
    db: &Db,
    cfg: &Config,
    ctx: &SiteCtx,
    kind: TemplateKind,
    input: Option<TemplateInput>,
) -> Result<Rendered> {
    let mut tpl = load_template(&db.read, &ctx.site.id, kind).await?;
    if let Some(i) = input {
        tpl = apply(tpl, &i)?;
    }
    let site = &ctx.site;
    let exp = u32::try_from(site.currency_exponent).unwrap_or(0);
    let mut vars = Vars::new();
    for (k, v) in [
        ("nama", "Budi".to_string()),
        ("produk", site.name.clone()),
        ("situs", site.name.clone()),
        ("link", format!("{}/r/{}/BUDI7K2", cfg.base_url, site.slug)),
        ("kode", "BUDI7K2".to_string()),
        ("diskon_teman", "10%".to_string()),
        ("komisi", "20%".to_string()),
        ("portal", format!("{}/a/contoh-token", cfg.base_url)),
        ("sisa_slot", "12".to_string()),
        ("jumlah", money::fmt(150_000, &site.currency, exp)),
        ("jumlah_ajak", "3".to_string()),
    ] {
        vars.insert(k.to_string(), v);
    }
    Ok(render_template(
        &tpl,
        &vars,
        limits::branding_on(cfg, &ctx.account, site),
    ))
}
