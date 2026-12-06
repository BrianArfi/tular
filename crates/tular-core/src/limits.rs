use crate::{
    Account, Config, Db, Plan, Site,
    accounts::effective_plan,
    error::{Error, Result},
    time,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Limits {
    pub sites: Option<i64>,
    pub active_promos: Option<i64>,
    pub conversions_per_month: Option<i64>,
    pub emails_per_month: Option<i64>,
    pub bulk_codes: bool,
    pub csv_export: bool,
    pub remove_branding: bool,
}

/// Limits per plan (Brian, 6 Dec 2026). Emails count only mail sent through Tular's own mail
/// server; a site with its own SMTP is unlimited and not counted (see `jobs::complete_via`).
pub fn for_plan(plan: Plan) -> Limits {
    match plan {
        Plan::Free => Limits {
            sites: Some(1),
            active_promos: Some(5),
            conversions_per_month: Some(200),
            emails_per_month: Some(100),
            bulk_codes: false,
            csv_export: false,
            remove_branding: false,
        },
        Plan::Pro => Limits {
            sites: Some(3),
            active_promos: None,
            conversions_per_month: Some(2000),
            emails_per_month: Some(1000),
            bulk_codes: true,
            csv_export: true,
            remove_branding: true,
        },
        Plan::Business => Limits {
            sites: Some(10),
            active_promos: None,
            conversions_per_month: Some(20_000),
            emails_per_month: Some(5000),
            bulk_codes: true,
            csv_export: true,
            remove_branding: true,
        },
        Plan::Selfhost => Limits {
            sites: None,
            active_promos: None,
            conversions_per_month: None,
            emails_per_month: None,
            bulk_codes: true,
            csv_export: true,
            remove_branding: true,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitKind {
    Sites,
    ActivePromos,
    ConversionsThisMonth,
    EmailsThisMonth,
    BulkCodes,
    CsvExport,
    RemoveBranding,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Usage {
    pub sites: i64,
    pub active_promos: i64,
    pub conversions_this_month: i64,
    pub emails_this_month: i64,
}

/// Err(LimitExceeded) when the account has no room for one more of `kind`
/// (counted kinds) or the plan does not include the feature (boolean kinds).
pub async fn check(db: &Db, cfg: &Config, account: &Account, kind: LimitKind) -> Result<()> {
    let limits = for_plan(effective_plan(account, cfg));
    let feature = |on: bool, what: &str| -> Result<()> {
        if on {
            Ok(())
        } else {
            Err(Error::LimitExceeded {
                what: what.to_string(),
                limit: 0,
            })
        }
    };
    let (what, max, used) = match kind {
        LimitKind::BulkCodes => return feature(limits.bulk_codes, "bulk_codes"),
        LimitKind::CsvExport => return feature(limits.csv_export, "csv_export"),
        LimitKind::RemoveBranding => return feature(limits.remove_branding, "remove_branding"),
        LimitKind::Sites => ("sites", limits.sites, 0),
        LimitKind::ActivePromos => ("active_promos", limits.active_promos, 1),
        LimitKind::ConversionsThisMonth => {
            ("conversions_per_month", limits.conversions_per_month, 2)
        }
        LimitKind::EmailsThisMonth => ("emails_per_month", limits.emails_per_month, 3),
    };
    let Some(max) = max else {
        return Ok(());
    };
    let u = usage(db, account).await?;
    let current = [
        u.sites,
        u.active_promos,
        u.conversions_this_month,
        u.emails_this_month,
    ][used];
    if current >= max {
        return Err(Error::LimitExceeded {
            what: what.to_string(),
            limit: max,
        });
    }
    Ok(())
}

pub async fn usage(db: &Db, account: &Account) -> Result<Usage> {
    let month = time::month_start_utc(time::now());
    let sites: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sites WHERE account_id = ? AND archived_at IS NULL",
    )
    .bind(&account.id)
    .fetch_one(&db.read)
    .await?;
    let active_promos: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM promos p JOIN sites s ON s.id = p.site_id
         WHERE s.account_id = ? AND p.status = 'active'",
    )
    .bind(&account.id)
    .fetch_one(&db.read)
    .await?;
    let conversions_this_month: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversions c JOIN sites s ON s.id = c.site_id
         WHERE s.account_id = ? AND c.created_at >= ?",
    )
    .bind(&account.id)
    .bind(month)
    .fetch_one(&db.read)
    .await?;
    let emails_this_month: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs j JOIN sites s ON s.id = j.site_id
         WHERE s.account_id = ? AND j.kind = 'send_email' AND j.status = 'done' AND j.via_own_smtp = 0 AND j.finished_at >= ?",
    )
    .bind(&account.id)
    .bind(month)
    .fetch_one(&db.read)
    .await?;
    Ok(Usage {
        sites,
        active_promos,
        conversions_this_month,
        emails_this_month,
    })
}

/// Whether the "Powered by Tular" line must be shown for this site.
/// Free: always. Selfhost: `cfg.branding && site.branding`. Paid: `site.branding`.
pub fn branding_on(cfg: &Config, account: &Account, site: &Site) -> bool {
    match effective_plan(account, cfg) {
        Plan::Free => true,
        Plan::Selfhost => cfg.branding && site.branding,
        _ => site.branding,
    }
}
