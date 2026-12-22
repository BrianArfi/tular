use crate::{
    links,
    program::{self, ProgramRow},
    templates,
    types::*,
    util::{
        self, audit_tx, decode_cursor, encode_cursor, like_escape, normalize_email, pct_encode,
    },
    webhooks,
};
use sqlx::{SqliteConnection, SqliteExecutor};
use tular_core::{
    Account, Actor, Config, Db, Error, Page, Result, Secrets, Site, SiteCtx,
    crypto::{random_token, sha256_hex},
    ids::new_id,
    invalid,
    mail::{Email, Mailer},
    phone, time,
};

// portal_url = {base_url}/a/{raw_portal_token}; link: see `links`

pub(crate) const AFF_SELECT: &str = "SELECT a.*,
    (SELECT code FROM codes WHERE affiliate_id = a.id AND kind = 'affiliate' ORDER BY created_at, id LIMIT 1) AS code,
    (SELECT p.name FROM affiliates p WHERE p.id = a.parent_id) AS parent_name
    FROM affiliates a";

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct AffRow {
    pub id: String,
    pub site_id: String,
    pub customer_id: Option<String>,
    pub parent_id: Option<String>,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: AffiliateStatus,
    pub l1_value_override: Option<i64>,
    pub l2_value_override: Option<i64>,
    pub share_token: String,
    pub payout_details_enc: Option<String>,
    pub source: AffiliateSource,
    pub created_at: i64,
    pub code: Option<String>,
    pub parent_name: Option<String>,
}

pub(crate) fn dto(
    r: AffRow,
    site: &Site,
    prog: Option<&ProgramRow>,
    base: Option<&str>,
    stats: Option<AffiliateStats>,
) -> Affiliate {
    let code = r.code.unwrap_or_default();
    Affiliate {
        link: links::link(base.unwrap_or(""), site, prog, &code),
        id: r.id,
        name: r.name,
        email: r.email,
        phone: r.phone,
        status: r.status,
        code,
        parent_id: r.parent_id,
        parent_name: r.parent_name,
        source: r.source,
        l1_value_override: r.l1_value_override,
        l2_value_override: r.l2_value_override,
        has_payout_details: r.payout_details_enc.is_some(),
        created_at: time::to_rfc3339(r.created_at),
        stats,
    }
}

/// Make the `link` of an affiliate returned by `get`/`list`/`update`/`by_portal_token`
/// absolute (those functions have no `Config`, so a redirect link is `/r/{slug}/{code}` there).
pub fn with_base(cfg: &Config, mut a: Affiliate) -> Affiliate {
    if a.link.starts_with('/') {
        a.link = format!("{}{}", cfg.base_url, a.link);
    }
    a
}

pub(crate) async fn load_row<'e, E: SqliteExecutor<'e>>(
    ex: E,
    site_id: &str,
    id: &str,
) -> Result<AffRow> {
    Ok(sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(format!(
        "{AFF_SELECT} WHERE a.id = ? AND a.site_id = ?"
    )))
    .bind(id)
    .bind(site_id)
    .fetch_one(ex)
    .await?)
}

/// Existing affiliate of this site that belongs to the buyer (by customer, email or phone).
pub(crate) async fn find_for_buyer(
    conn: &mut SqliteConnection,
    site_id: &str,
    customer_id: Option<&str>,
    email: Option<&str>,
    phone: Option<&str>,
) -> Result<Option<AffRow>> {
    Ok(sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(format!(
        "{AFF_SELECT} WHERE a.site_id = ?1 AND (
            (?2 IS NOT NULL AND a.customer_id = ?2)
            OR (?3 IS NOT NULL AND a.email = ?3)
            OR (?4 IS NOT NULL AND a.phone = ?4))
         ORDER BY a.created_at LIMIT 1"
    )))
    .bind(site_id)
    .bind(customer_id)
    .bind(email)
    .bind(phone)
    .fetch_optional(&mut *conn)
    .await?)
}

pub(crate) struct NewAff {
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub parent_id: Option<String>,
    pub status: AffiliateStatus,
    pub source: AffiliateSource,
    pub customer_id: Option<String>,
    pub custom_code: Option<String>,
}

pub(crate) struct Made {
    pub row: AffRow,
    pub portal_raw: String,
}

fn valid_code(raw: &str) -> Result<String> {
    let c = raw.trim().to_uppercase();
    let ok = (3..=32).contains(&c.len())
        && c.chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '-' || ch == '_');
    if !ok {
        return Err(invalid(
            "code",
            "invalid_code",
            "code must be 3 to 32 characters: A-Z, 0-9, dash or underscore",
        ));
    }
    Ok(c)
}

fn clean_contact(
    email: Option<&str>,
    phone_raw: Option<&str>,
) -> Result<(Option<String>, Option<String>)> {
    let email = match email.map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => Some(
            normalize_email(e)
                .ok_or_else(|| invalid("email", "invalid_email", "email address is not valid"))?,
        ),
        None => None,
    };
    let phone = match phone_raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => Some(
            phone::normalize(p)
                .ok_or_else(|| invalid("phone", "invalid_phone", "phone number is not valid"))?,
        ),
        None => None,
    };
    Ok((email, phone))
}

async fn resolve_parent(
    conn: &mut SqliteConnection,
    site_id: &str,
    parent_code: Option<&str>,
) -> Result<Option<String>> {
    let Some(pc) = parent_code.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let bad = || invalid("parent_code", "unknown_parent", "parent code not found");
    let r = tular_promo::codes::resolve(&mut *conn, site_id, pc)
        .await?
        .ok_or_else(bad)?;
    let pid = r.affiliate_id.ok_or_else(bad)?;
    let status: Option<AffiliateStatus> =
        sqlx::query_scalar("SELECT status FROM affiliates WHERE id = ? AND site_id = ?")
            .bind(&pid)
            .bind(site_id)
            .fetch_optional(&mut *conn)
            .await?;
    match status {
        Some(AffiliateStatus::Blocked) | None => Err(bad()),
        _ => Ok(Some(pid)),
    }
}

/// Insert an affiliate plus its code on the caller's connection (inside a transaction).
pub(crate) async fn insert_affiliate(
    conn: &mut SqliteConnection,
    site_id: &str,
    n: NewAff,
) -> Result<Made> {
    if let Some(e) = &n.email {
        let n_: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM affiliates WHERE site_id = ? AND email = ?")
                .bind(site_id)
                .bind(e)
                .fetch_one(&mut *conn)
                .await?;
        if n_ > 0 {
            return Err(Error::Conflict(
                "an affiliate with this email already exists".into(),
            ));
        }
    }
    if let Some(p) = &n.phone {
        let n_: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM affiliates WHERE site_id = ? AND phone = ?")
                .bind(site_id)
                .bind(p)
                .fetch_one(&mut *conn)
                .await?;
        if n_ > 0 {
            return Err(Error::Conflict(
                "an affiliate with this phone already exists".into(),
            ));
        }
    }
    let id = new_id("aff");
    let portal_raw = random_token(24);
    sqlx::query(
        "INSERT INTO affiliates (id, site_id, customer_id, parent_id, name, email, phone, status,
           portal_token_hash, share_token, source, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(site_id)
    .bind(&n.customer_id)
    .bind(&n.parent_id)
    .bind(&n.name)
    .bind(&n.email)
    .bind(&n.phone)
    .bind(n.status)
    .bind(sha256_hex(&portal_raw))
    .bind(random_token(9))
    .bind(n.source)
    .bind(time::now())
    .execute(&mut *conn)
    .await?;
    if let Some(custom) = &n.custom_code {
        let code = valid_code(custom)?;
        let r = sqlx::query(
            "INSERT INTO codes (id, site_id, code, kind, affiliate_id, created_at)
             VALUES (?, ?, ?, 'affiliate', ?, ?)
             ON CONFLICT (site_id, code) DO NOTHING",
        )
        .bind(new_id("cod"))
        .bind(site_id)
        .bind(&code)
        .bind(&id)
        .bind(time::now())
        .execute(&mut *conn)
        .await?;
        if r.rows_affected() == 0 {
            return Err(Error::Conflict("this code is already in use".into()));
        }
    } else {
        tular_promo::codes::create_affiliate_code(&mut *conn, site_id, &id, &n.name).await?;
    }
    let row = load_row(&mut *conn, site_id, &id).await?;
    Ok(Made { row, portal_raw })
}

pub(crate) fn portal_url(cfg: &Config, raw: &str) -> String {
    format!("{}/a/{raw}", cfg.base_url)
}

fn eff_l1(a: &AffRow, p: Option<&ProgramRow>) -> Option<(RateType, i64)> {
    p.map(|p| (p.l1_type, a.l1_value_override.unwrap_or(p.l1_value)))
}

/// Template variables describing an affiliate (no portal).
pub(crate) fn affiliate_vars(
    cfg: &Config,
    site: &Site,
    a: &AffRow,
    p: Option<&ProgramRow>,
) -> Vars {
    let exp = u32::try_from(site.currency_exponent).unwrap_or(0);
    let code = a.code.clone().unwrap_or_default();
    let discount = p
        .map(|p| {
            templates::rate_text(
                site.locale,
                util::rate_str(p.buyer_discount_type),
                p.buyer_discount_value,
                &site.currency,
                exp,
            )
        })
        .unwrap_or_else(|| "0%".to_string());
    let komisi = eff_l1(a, p)
        .map(|(t, v)| templates::rate_text(site.locale, util::rate_str(t), v, &site.currency, exp))
        .unwrap_or_else(|| "0%".to_string());
    let mut v = Vars::new();
    v.insert("nama".into(), a.name.clone());
    v.insert("produk".into(), site.name.clone());
    v.insert("situs".into(), site.name.clone());
    v.insert("link".into(), links::link(&cfg.base_url, site, p, &code));
    v.insert("kode".into(), code);
    v.insert("diskon_teman".into(), discount);
    v.insert("komisi".into(), komisi);
    v
}

pub(crate) async fn build_share_kit(
    db: &Db,
    cfg: &Config,
    site: &Site,
    account: &Account,
    a: &AffRow,
    p: Option<&ProgramRow>,
) -> Result<ShareKit> {
    let vars = affiliate_vars(cfg, site, a, p);
    let rendered = templates::render(db, cfg, site, account, TemplateKind::Share, &vars).await?;
    let link = vars.get("link").cloned().unwrap_or_default();
    let msg = rendered.body;
    Ok(ShareKit {
        code: a.code.clone().unwrap_or_default(),
        wa_url: format!("https://wa.me/?text={}", pct_encode(&msg)),
        telegram_url: format!(
            "https://t.me/share/url?url={}&text={}",
            pct_encode(&link),
            pct_encode(&msg)
        ),
        x_url: format!("https://twitter.com/intent/tweet?text={}", pct_encode(&msg)),
        friend_discount: vars.get("diskon_teman").cloned().unwrap_or_default(),
        commission: vars.get("komisi").cloned().unwrap_or_default(),
        branding: tular_core::limits::branding_on(cfg, account, site),
        link,
        message: msg,
    })
}

/// Unique email/phone per site (else Conflict); parent via `parent_code` (affiliate code of the same site).
pub async fn create(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    ctx: &SiteCtx,
    input: NewAffiliate,
    source: AffiliateSource,
) -> Result<CreatedAffiliate> {
    let _ = secrets;
    let name = input.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(invalid(
            "name",
            "invalid_name",
            "name must be 1 to 120 characters",
        ));
    }
    let (email, phone) = clean_contact(input.email.as_deref(), input.phone.as_deref())?;
    let mut tx = db.write.begin().await?;
    let parent_id = resolve_parent(&mut tx, &ctx.site.id, input.parent_code.as_deref()).await?;
    let made = insert_affiliate(
        &mut tx,
        &ctx.site.id,
        NewAff {
            name,
            email,
            phone,
            parent_id,
            status: input.status.unwrap_or(AffiliateStatus::Active),
            source,
            customer_id: None,
            custom_code: input.code,
        },
    )
    .await?;
    let prog = program::load(&mut *tx, &ctx.site.id).await?;
    let d = dto(
        made.row.clone(),
        &ctx.site,
        prog.as_ref(),
        Some(&cfg.base_url),
        None,
    );
    webhooks::emit(
        &mut tx,
        &ctx.site.id,
        "affiliate.created",
        serde_json::json!({ "affiliate": d }),
    )
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "affiliate.create",
        Some(&made.row.id),
        serde_json::json!({ "source": source }),
    )
    .await?;
    tx.commit().await?;
    let share_kit =
        build_share_kit(db, cfg, &ctx.site, &ctx.account, &made.row, prog.as_ref()).await?;
    Ok(CreatedAffiliate {
        affiliate: d,
        portal_url: portal_url(cfg, &made.portal_raw),
        share_kit,
    })
}

pub async fn list(
    db: &Db,
    ctx: &SiteCtx,
    status: Option<AffiliateStatus>,
    q: Option<&str>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<Page<Affiliate>> {
    let limit = limit.clamp(1, 200);
    let mut sql = format!("{AFF_SELECT} WHERE a.site_id = ?");
    let q = q.map(str::trim).filter(|s| !s.is_empty());
    let cur = decode_cursor(cursor);
    if status.is_some() {
        sql.push_str(" AND a.status = ?");
    }
    if q.is_some() {
        sql.push_str(
            " AND (a.name LIKE ? ESCAPE '\\' OR a.email LIKE ? ESCAPE '\\' OR a.phone LIKE ? ESCAPE '\\'
              OR EXISTS (SELECT 1 FROM codes c WHERE c.affiliate_id = a.id AND c.code LIKE ? ESCAPE '\\'))",
        );
    }
    if cur.is_some() {
        sql.push_str(" AND (a.created_at < ? OR (a.created_at = ? AND a.id < ?))");
    }
    sql.push_str(" ORDER BY a.created_at DESC, a.id DESC LIMIT ?");
    let mut query = sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(sql)).bind(&ctx.site.id);
    if let Some(s) = status {
        query = query.bind(s);
    }
    if let Some(q) = q {
        let pat = format!("%{}%", like_escape(q));
        query = query
            .bind(pat.clone())
            .bind(pat.clone())
            .bind(pat.clone())
            .bind(pat);
    }
    if let Some((ts, id)) = &cur {
        query = query.bind(*ts).bind(*ts).bind(id.clone());
    }
    let mut rows = query.bind(limit + 1).fetch_all(&db.read).await?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let next = if more {
        rows.last().map(|r| encode_cursor(r.created_at, &r.id))
    } else {
        None
    };
    let prog = program::load(&db.read, &ctx.site.id).await?;
    Ok(Page::new(
        rows.into_iter()
            .map(|r| dto(r, &ctx.site, prog.as_ref(), None, None))
            .collect(),
        next,
    ))
}

/// With stats. A redirect `link` is relative, see `with_base`.
pub async fn get(db: &Db, ctx: &SiteCtx, id: &str) -> Result<Affiliate> {
    let row = load_row(&db.read, &ctx.site.id, id).await?;
    let st = stats(db, &ctx.site.id, id).await?;
    let prog = program::load(&db.read, &ctx.site.id).await?;
    Ok(dto(row, &ctx.site, prog.as_ref(), None, Some(st)))
}

pub async fn update(db: &Db, ctx: &SiteCtx, id: &str, patch: AffiliatePatch) -> Result<Affiliate> {
    let mut tx = db.write.begin().await?;
    let mut row = load_row(&mut *tx, &ctx.site.id, id).await?;
    let prog = program::load(&mut *tx, &ctx.site.id).await?;
    if let Some(n) = patch.name {
        let n = n.trim().to_string();
        if n.is_empty() || n.chars().count() > 120 {
            return Err(invalid(
                "name",
                "invalid_name",
                "name must be 1 to 120 characters",
            ));
        }
        row.name = n;
    }
    if let Some(s) = patch.status {
        row.status = s;
    }
    let check = |field: &str, v: i64, t: Option<RateType>| -> Result<()> {
        if v < 0 || (t == Some(RateType::Percent) && v > 10_000) {
            return Err(invalid(field, "invalid_rate", "override out of range"));
        }
        Ok(())
    };
    if let Some(v) = patch.l1_value_override {
        if let Some(x) = v {
            check("l1_value_override", x, prog.as_ref().map(|p| p.l1_type))?;
        }
        row.l1_value_override = v;
    }
    if let Some(v) = patch.l2_value_override {
        if let Some(x) = v {
            check("l2_value_override", x, prog.as_ref().map(|p| p.l2_type))?;
        }
        row.l2_value_override = v;
    }
    sqlx::query(
        "UPDATE affiliates SET name = ?, status = ?, l1_value_override = ?, l2_value_override = ?
         WHERE id = ? AND site_id = ?",
    )
    .bind(&row.name)
    .bind(row.status)
    .bind(row.l1_value_override)
    .bind(row.l2_value_override)
    .bind(id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "affiliate.update",
        Some(id),
        serde_json::json!({}),
    )
    .await?;
    let fresh = load_row(&mut *tx, &ctx.site.id, id).await?;
    tx.commit().await?;
    let st = stats(db, &ctx.site.id, id).await?;
    Ok(dto(fresh, &ctx.site, prog.as_ref(), None, Some(st)))
}

/// Returns the new `portal_url`.
pub async fn rotate_portal(db: &Db, cfg: &Config, ctx: &SiteCtx, id: &str) -> Result<String> {
    let raw = random_token(24);
    let r = sqlx::query("UPDATE affiliates SET portal_token_hash = ? WHERE id = ? AND site_id = ?")
        .bind(sha256_hex(&raw))
        .bind(id)
        .bind(&ctx.site.id)
        .execute(&db.write)
        .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(portal_url(cfg, &raw))
}

pub(crate) async fn stats_conn(
    conn: &mut SqliteConnection,
    site_id: &str,
    affiliate_id: &str,
) -> Result<AffiliateStats> {
    type Row = (i64, i64, i64, i64, i64, i64, i64, i64, i64);
    let r: Row = sqlx::query_as(
        "SELECT
           (SELECT COUNT(*) FROM clicks WHERE site_id = ?1 AND affiliate_id = ?2),
           (SELECT COUNT(DISTINCT visitor_hash) FROM clicks WHERE site_id = ?1 AND affiliate_id = ?2),
           (SELECT COUNT(*) FROM conversions WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'completed'),
           (SELECT COUNT(DISTINCT c.conversion_id) FROM commissions c JOIN conversions v ON v.id = c.conversion_id
              WHERE c.site_id = ?1 AND c.affiliate_id = ?2 AND c.level = 2 AND c.kind = 'commission' AND v.status = 'completed'),
           (SELECT COALESCE(SUM(amount_paid), 0) FROM conversions WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'completed'),
           (SELECT COALESCE(SUM(amount), 0) FROM commissions WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'pending'),
           (SELECT COALESCE(SUM(amount), 0) FROM commissions WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'approved'),
           (SELECT COALESCE(SUM(amount), 0) FROM commissions WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'paid'),
           (SELECT COALESCE(SUM(amount), 0) FROM payouts WHERE site_id = ?1 AND affiliate_id = ?2 AND status = 'requested')",
    )
    .bind(site_id)
    .bind(affiliate_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(AffiliateStats {
        clicks: r.0,
        unique_clicks: r.1,
        referrals_l1: r.2,
        referrals_l2: r.3,
        revenue_l1: r.4,
        pending: r.5,
        approved: r.6,
        paid: r.7,
        requested: r.8,
        available: r.6 - r.8,
    })
}

pub async fn stats(db: &Db, site_id: &str, affiliate_id: &str) -> Result<AffiliateStats> {
    let mut conn = db.read.acquire().await?;
    stats_conn(&mut conn, site_id, affiliate_id).await
}

pub async fn referrals(
    db: &Db,
    site_id: &str,
    affiliate_id: &str,
    limit: i64,
) -> Result<Vec<Referral>> {
    #[derive(sqlx::FromRow)]
    struct RefRow {
        conversion_id: String,
        level: i64,
        cname: Option<String>,
        cemail: Option<String>,
        amount_paid: i64,
        commission: i64,
        commission_status: String,
        status: String,
        occurred_at: i64,
    }
    let rows = sqlx::query_as::<_, RefRow>(
        "SELECT c.conversion_id AS conversion_id, c.level AS level, cu.name AS cname, cu.email AS cemail,
                v.amount_paid AS amount_paid, c.amount AS commission, c.status AS commission_status,
                v.status AS status, v.occurred_at AS occurred_at
         FROM commissions c
         JOIN conversions v ON v.id = c.conversion_id
         LEFT JOIN customers cu ON cu.id = v.customer_id
         WHERE c.site_id = ? AND c.affiliate_id = ? AND c.kind = 'commission'
         ORDER BY v.occurred_at DESC, c.id DESC LIMIT ?",
    )
    .bind(site_id)
    .bind(affiliate_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(&db.read)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let shown = match (&r.cname, &r.cemail) {
                (Some(n), _) if !n.trim().is_empty() => n.clone(),
                (_, Some(e)) => e.split('@').next().unwrap_or("").to_string(),
                _ => String::new(),
            };
            Referral {
                conversion_id: r.conversion_id,
                level: r.level,
                name_masked: util::mask_name(&shown),
                amount_paid: r.amount_paid,
                commission: r.commission,
                commission_status: r.commission_status,
                status: r.status,
                occurred_at: time::to_rfc3339(r.occurred_at),
            }
        })
        .collect())
}

/// Public portal lookup by raw token. A redirect `link` is relative, see `with_base`.
pub async fn by_portal_token(db: &Db, raw: &str) -> Result<(Site, Affiliate)> {
    let row = sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(format!(
        "{AFF_SELECT} WHERE a.portal_token_hash = ?"
    )))
    .bind(sha256_hex(raw.trim()))
    .fetch_one(&db.read)
    .await?;
    let site = util::load_site(&db.read, &row.site_id).await?;
    let st = stats(db, &site.id, &row.id).await?;
    let prog = program::load(&db.read, &site.id).await?;
    let a = dto(row, &site, prog.as_ref(), None, Some(st));
    Ok((site, a))
}

pub async fn share_kit(
    db: &Db,
    cfg: &Config,
    site: &Site,
    account: &Account,
    affiliate_id: &str,
) -> Result<ShareKit> {
    let row = load_row(&db.read, &site.id, affiliate_id).await?;
    let prog = program::load(&db.read, &site.id).await?;
    build_share_kit(db, cfg, site, account, &row, prog.as_ref()).await
}

pub async fn by_share_token(db: &Db, cfg: &Config, site_id: &str, token: &str) -> Result<ShareKit> {
    let row = sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(format!(
        "{AFF_SELECT} WHERE a.site_id = ? AND a.share_token = ?"
    )))
    .bind(site_id)
    .bind(token.trim())
    .fetch_one(&db.read)
    .await?;
    if row.status == AffiliateStatus::Blocked {
        return Err(Error::NotFound);
    }
    let site = util::load_site(&db.read, site_id).await?;
    let account = util::load_account(&db.read, &site.account_id).await?;
    let prog = program::load(&db.read, site_id).await?;
    build_share_kit(db, cfg, &site, &account, &row, prog.as_ref()).await
}

/// Public `/j/{slug}` signup. Requires `program.open_signup`; status `pending` when
/// `signup_requires_approval`.
#[allow(clippy::too_many_arguments)]
pub async fn signup(
    db: &Db,
    cfg: &Config,
    secrets: &Secrets,
    site_slug: &str,
    name: &str,
    email: Option<&str>,
    phone: Option<&str>,
    parent_code: Option<&str>,
) -> Result<CreatedAffiliate> {
    let _ = secrets;
    let site = tular_core::sites::by_slug(db, site_slug).await?;
    let account = util::load_account(&db.read, &site.account_id).await?;
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(invalid(
            "name",
            "invalid_name",
            "name must be 1 to 120 characters",
        ));
    }
    let (email, phone) = clean_contact(email, phone)?;
    if email.is_none() && phone.is_none() {
        return Err(invalid(
            "email",
            "contact_required",
            "email or phone is required",
        ));
    }
    let mut tx = db.write.begin().await?;
    let prog = program::load(&mut *tx, &site.id)
        .await?
        .filter(|p| p.status == ProgramStatus::Active && p.open_signup)
        .ok_or(Error::NotFound)?;
    let parent_id = resolve_parent(&mut tx, &site.id, parent_code).await?;
    let status = if prog.signup_requires_approval {
        AffiliateStatus::Pending
    } else {
        AffiliateStatus::Active
    };
    let made = insert_affiliate(
        &mut tx,
        &site.id,
        NewAff {
            name,
            email,
            phone,
            parent_id,
            status,
            source: AffiliateSource::Signup,
            customer_id: None,
            custom_code: None,
        },
    )
    .await?;
    let d = dto(
        made.row.clone(),
        &site,
        Some(&prog),
        Some(&cfg.base_url),
        None,
    );
    webhooks::emit(
        &mut tx,
        &site.id,
        "affiliate.created",
        serde_json::json!({ "affiliate": d }),
    )
    .await?;
    audit_tx(
        &mut tx,
        Some(&account.id),
        Some(&site.id),
        &Actor::System,
        "affiliate.signup",
        Some(&made.row.id),
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    let share_kit = build_share_kit(db, cfg, &site, &account, &made.row, Some(&prog)).await?;
    Ok(CreatedAffiliate {
        affiliate: d,
        portal_url: portal_url(cfg, &made.portal_raw),
        share_kit,
    })
}

/// Rotates the token and emails `portal_link_email`. Always `Ok` (no account enumeration).
pub async fn request_portal_link(
    db: &Db,
    cfg: &Config,
    mailer: &dyn Mailer,
    site_slug: &str,
    email: &str,
) -> Result<()> {
    if let Err(e) = request_portal_link_inner(db, cfg, mailer, site_slug, email).await {
        tracing::warn!("portal link request failed: {e}");
    }
    Ok(())
}

async fn request_portal_link_inner(
    db: &Db,
    cfg: &Config,
    mailer: &dyn Mailer,
    site_slug: &str,
    email: &str,
) -> Result<()> {
    let Some(email) = normalize_email(email) else {
        return Ok(());
    };
    let Ok(site) = tular_core::sites::by_slug(db, site_slug).await else {
        return Ok(());
    };
    let row = sqlx::query_as::<_, AffRow>(sqlx::AssertSqlSafe(format!(
        "{AFF_SELECT} WHERE a.site_id = ? AND a.email = ?"
    )))
    .bind(&site.id)
    .bind(&email)
    .fetch_optional(&db.read)
    .await?;
    let Some(row) = row.filter(|r| r.status != AffiliateStatus::Blocked) else {
        return Ok(());
    };
    let raw = random_token(24);
    sqlx::query("UPDATE affiliates SET portal_token_hash = ? WHERE id = ? AND site_id = ?")
        .bind(sha256_hex(&raw))
        .bind(&row.id)
        .bind(&site.id)
        .execute(&db.write)
        .await?;
    let account = util::load_account(&db.read, &site.account_id).await?;
    let prog = program::load(&db.read, &site.id).await?;
    let mut vars = affiliate_vars(cfg, &site, &row, prog.as_ref());
    vars.insert("portal".into(), portal_url(cfg, &raw));
    let r = templates::render(
        db,
        cfg,
        &site,
        &account,
        TemplateKind::PortalLinkEmail,
        &vars,
    )
    .await?;
    let mut text = r.body;
    if tular_core::limits::branding_on(cfg, &account, &site) {
        text.push_str(templates::email_footer(site.locale));
    }
    mailer
        .send(Email {
            to: email,
            subject: r.subject,
            text,
        })
        .await
}

pub async fn set_payout_details(
    db: &Db,
    secrets: &Secrets,
    site_id: &str,
    affiliate_id: &str,
    details: PayoutDetails,
) -> Result<()> {
    let method = details.method.trim().to_lowercase();
    if method != "bank" && method != "ewallet" {
        return Err(invalid(
            "method",
            "invalid_method",
            "method must be bank or ewallet",
        ));
    }
    let provider = details.provider.trim().to_string();
    let number = details.account_number.trim().to_string();
    let holder = details.account_name.trim().to_string();
    if provider.is_empty() || provider.len() > 60 {
        return Err(invalid(
            "provider",
            "invalid_provider",
            "provider is required",
        ));
    }
    if number.len() < 3 || number.len() > 40 {
        return Err(invalid(
            "account_number",
            "invalid_account",
            "account number is not valid",
        ));
    }
    if holder.is_empty() || holder.len() > 120 {
        return Err(invalid(
            "account_name",
            "invalid_name",
            "account name is required",
        ));
    }
    let clean = PayoutDetails {
        method,
        provider,
        account_number: number,
        account_name: holder,
    };
    let enc = secrets.encrypt(&serde_json::to_string(&clean)?);
    let r =
        sqlx::query("UPDATE affiliates SET payout_details_enc = ? WHERE id = ? AND site_id = ?")
            .bind(enc)
            .bind(affiliate_id)
            .bind(site_id)
            .execute(&db.write)
            .await?;
    if r.rows_affected() == 0 {
        return Err(Error::NotFound);
    }
    Ok(())
}
