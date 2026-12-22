use crate::types::*;
use sqlx::SqliteExecutor;
use tular_core::{Db, Result, SiteCtx, ids::new_id, invalid, time};

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct ProgramRow {
    pub id: String,
    pub status: ProgramStatus,
    pub l1_type: RateType,
    pub l1_value: i64,
    pub l2_type: RateType,
    pub l2_value: i64,
    pub buyer_discount_type: RateType,
    pub buyer_discount_value: i64,
    pub buyer_discount_max: Option<i64>,
    pub buyer_discount_stackable: bool,
    pub hold_days: i64,
    pub cookie_days: i64,
    pub attribution: Attribution,
    pub min_payout: i64,
    pub auto_enroll_buyers: bool,
    pub open_signup: bool,
    pub signup_requires_approval: bool,
    pub landing_url: Option<String>,
    pub link_mode: LinkMode,
    pub widget_page: Option<String>,
    pub updated_at: i64,
}

impl From<ProgramRow> for Program {
    fn from(r: ProgramRow) -> Self {
        Program {
            id: r.id,
            status: r.status,
            l1_type: r.l1_type,
            l1_value: r.l1_value,
            l2_type: r.l2_type,
            l2_value: r.l2_value,
            buyer_discount_type: r.buyer_discount_type,
            buyer_discount_value: r.buyer_discount_value,
            buyer_discount_max: r.buyer_discount_max,
            buyer_discount_stackable: r.buyer_discount_stackable,
            hold_days: r.hold_days,
            cookie_days: r.cookie_days,
            attribution: r.attribution,
            min_payout: r.min_payout,
            auto_enroll_buyers: r.auto_enroll_buyers,
            open_signup: r.open_signup,
            signup_requires_approval: r.signup_requires_approval,
            landing_url: r.landing_url,
            link_mode: r.link_mode,
            widget_page: r.widget_page,
            updated_at: time::to_rfc3339(r.updated_at),
        }
    }
}

pub(crate) async fn load<'e, E: SqliteExecutor<'e>>(
    ex: E,
    site_id: &str,
) -> Result<Option<ProgramRow>> {
    Ok(
        sqlx::query_as::<_, ProgramRow>("SELECT * FROM programs WHERE site_id = ?")
            .bind(site_id)
            .fetch_optional(ex)
            .await?,
    )
}

pub async fn get(db: &Db, ctx: &SiteCtx) -> Result<Option<Program>> {
    Ok(load(&db.read, &ctx.site.id).await?.map(Program::from))
}

fn check_rate(field: &str, t: RateType, v: i64) -> Result<()> {
    if v < 0 || (t == RateType::Percent && v > 10_000) {
        return Err(invalid(
            field,
            "invalid_rate",
            "percent values are basis points (0 to 10000), fixed values must be zero or more",
        ));
    }
    Ok(())
}

/// The widget reported itself on `page`. Remembered only when that is the program's landing page:
/// from then on `link_mode = auto` hands out links on the site's own domain.
pub async fn note_widget(db: &Db, ctx: &SiteCtx, page: &str) -> Result<()> {
    let page = page.trim();
    if page.is_empty() || page.len() > 2000 {
        return Ok(());
    }
    let Some(p) = load(&db.read, &ctx.site.id).await? else {
        return Ok(());
    };
    if p.widget_page.as_deref() == Some(page) || !crate::links::is_landing(&ctx.site, &p, page) {
        return Ok(());
    }
    sqlx::query("UPDATE programs SET widget_page = ? WHERE id = ? AND site_id = ?")
        .bind(page)
        .bind(&p.id)
        .bind(&ctx.site.id)
        .execute(&db.write)
        .await?;
    Ok(())
}

/// Creates the program with defaults when missing, then applies the given fields.
pub async fn upsert(db: &Db, ctx: &SiteCtx, input: ProgramInput) -> Result<Program> {
    let now = time::now();
    let mut tx = db.write.begin().await?;
    sqlx::query(
        "INSERT INTO programs (id, site_id, created_at, updated_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (site_id) DO NOTHING",
    )
    .bind(new_id("prg"))
    .bind(&ctx.site.id)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let mut p = load(&mut *tx, &ctx.site.id)
        .await?
        .ok_or(tular_core::Error::NotFound)?;
    if let Some(v) = input.status {
        p.status = v;
    }
    if let Some(v) = input.l1_type {
        p.l1_type = v;
    }
    if let Some(v) = input.l1_value {
        p.l1_value = v;
    }
    if let Some(v) = input.l2_type {
        p.l2_type = v;
    }
    if let Some(v) = input.l2_value {
        p.l2_value = v;
    }
    if let Some(v) = input.buyer_discount_type {
        p.buyer_discount_type = v;
    }
    if let Some(v) = input.buyer_discount_value {
        p.buyer_discount_value = v;
    }
    if let Some(v) = input.buyer_discount_max {
        p.buyer_discount_max = v;
    }
    if let Some(v) = input.buyer_discount_stackable {
        p.buyer_discount_stackable = v;
    }
    if let Some(v) = input.hold_days {
        p.hold_days = v;
    }
    if let Some(v) = input.cookie_days {
        p.cookie_days = v;
    }
    if let Some(v) = input.attribution {
        p.attribution = v;
    }
    if let Some(v) = input.min_payout {
        p.min_payout = v;
    }
    if let Some(v) = input.auto_enroll_buyers {
        p.auto_enroll_buyers = v;
    }
    if let Some(v) = input.open_signup {
        p.open_signup = v;
    }
    if let Some(v) = input.signup_requires_approval {
        p.signup_requires_approval = v;
    }
    if let Some(v) = input.link_mode {
        p.link_mode = v;
    }
    if let Some(v) = input.landing_url {
        p.landing_url = match v {
            Some(s) if s.trim().is_empty() => None,
            Some(s) => {
                let s = s.trim().to_string();
                if !(s.starts_with("http://") || s.starts_with("https://")) || s.len() > 2000 {
                    return Err(invalid(
                        "landing_url",
                        "invalid_url",
                        "landing_url must be an http(s) URL",
                    ));
                }
                Some(s)
            }
            None => None,
        };
    }
    check_rate("l1_value", p.l1_type, p.l1_value)?;
    check_rate("l2_value", p.l2_type, p.l2_value)?;
    check_rate(
        "buyer_discount_value",
        p.buyer_discount_type,
        p.buyer_discount_value,
    )?;
    if p.buyer_discount_max.is_some_and(|m| m < 0) {
        return Err(invalid(
            "buyer_discount_max",
            "invalid_amount",
            "buyer_discount_max must be zero or more",
        ));
    }
    if p.hold_days < 0 || p.hold_days > 365 {
        return Err(invalid(
            "hold_days",
            "invalid_days",
            "hold_days must be 0 to 365",
        ));
    }
    if p.cookie_days < 1 || p.cookie_days > 365 {
        return Err(invalid(
            "cookie_days",
            "invalid_days",
            "cookie_days must be 1 to 365",
        ));
    }
    if p.min_payout < 0 {
        return Err(invalid(
            "min_payout",
            "invalid_amount",
            "min_payout must be zero or more",
        ));
    }
    p.updated_at = now;
    sqlx::query(
        "UPDATE programs SET status=?, l1_type=?, l1_value=?, l2_type=?, l2_value=?,
           buyer_discount_type=?, buyer_discount_value=?, buyer_discount_max=?, buyer_discount_stackable=?,
           hold_days=?, cookie_days=?, attribution=?, min_payout=?, auto_enroll_buyers=?, open_signup=?,
           signup_requires_approval=?, landing_url=?, link_mode=?, updated_at=?
         WHERE id=? AND site_id=?",
    )
    .bind(p.status)
    .bind(p.l1_type)
    .bind(p.l1_value)
    .bind(p.l2_type)
    .bind(p.l2_value)
    .bind(p.buyer_discount_type)
    .bind(p.buyer_discount_value)
    .bind(p.buyer_discount_max)
    .bind(p.buyer_discount_stackable)
    .bind(p.hold_days)
    .bind(p.cookie_days)
    .bind(p.attribution)
    .bind(p.min_payout)
    .bind(p.auto_enroll_buyers)
    .bind(p.open_signup)
    .bind(p.signup_requires_approval)
    .bind(&p.landing_url)
    .bind(p.link_mode)
    .bind(p.updated_at)
    .bind(&p.id)
    .bind(&ctx.site.id)
    .execute(&mut *tx)
    .await?;
    crate::util::audit_tx(
        &mut tx,
        Some(&ctx.account.id),
        Some(&ctx.site.id),
        &ctx.actor,
        "program.upsert",
        Some(&p.id),
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(p.into())
}
