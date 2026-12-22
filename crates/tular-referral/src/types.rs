//! DTOs of the referral engine (contract section 6). Timestamps cross the API as RFC 3339 strings.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tular_promo::CustomerInput;
use utoipa::ToSchema;

macro_rules! string_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type)]
        #[serde(rename_all = "snake_case")]
        #[sqlx(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }
    };
}

string_enum!(ProgramStatus { Active, Paused });
string_enum!(
    /// `percent` values are basis points (1000 = 10%); `fixed` is minor units.
    RateType { Percent, Fixed }
);
string_enum!(Attribution {
    LastClick,
    FirstClick
});
string_enum!(
    /// Where affiliate links point. `auto`: the site's own domain once the widget has been seen on
    /// the landing page, else the Tular redirect. `direct`: always the own domain (`?ref=CODE`).
    /// `tular`: always the redirect (`/r/{slug}/{code}`).
    LinkMode { Auto, Direct, Tular }
);
string_enum!(AffiliateStatus {
    Pending,
    Active,
    Blocked
});
string_enum!(AffiliateSource {
    Manual,
    Buyer,
    Signup,
    Api
});
string_enum!(ConversionStatus {
    Completed,
    Refunded
});
string_enum!(ConversionSource { Api, Manual, Mcp });
string_enum!(CommissionStatus {
    Pending,
    Approved,
    Paid,
    Reversed
});
string_enum!(CommissionKind {
    Commission,
    Adjustment
});
string_enum!(PayoutStatus {
    Requested,
    Paid,
    Rejected
});
string_enum!(ClickSource { Redirect, Widget });
string_enum!(TemplateKind {
    Share,
    ThankYouEmail,
    ReminderEmail,
    PayoutPaidEmail,
    PortalLinkEmail
});

impl TemplateKind {
    pub const ALL: [TemplateKind; 5] = [
        TemplateKind::Share,
        TemplateKind::ThankYouEmail,
        TemplateKind::ReminderEmail,
        TemplateKind::PayoutPaidEmail,
        TemplateKind::PortalLinkEmail,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            TemplateKind::Share => "share",
            TemplateKind::ThankYouEmail => "thank_you_email",
            TemplateKind::ReminderEmail => "reminder_email",
            TemplateKind::PayoutPaidEmail => "payout_paid_email",
            TemplateKind::PortalLinkEmail => "portal_link_email",
        }
    }
}

// ---------------------------------------------------------------- program

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Program {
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
    /// Landing page where the widget last reported itself (`null` = not seen yet).
    pub widget_page: Option<String>,
    pub updated_at: String,
}

/// Upsert input: creates with defaults (contract section 3) then applies the given fields.
/// For nullable columns `Some(None)` clears the value.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ProgramInput {
    pub status: Option<ProgramStatus>,
    pub l1_type: Option<RateType>,
    pub l1_value: Option<i64>,
    pub l2_type: Option<RateType>,
    pub l2_value: Option<i64>,
    pub buyer_discount_type: Option<RateType>,
    pub buyer_discount_value: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub buyer_discount_max: Option<Option<i64>>,
    pub buyer_discount_stackable: Option<bool>,
    pub hold_days: Option<i64>,
    pub cookie_days: Option<i64>,
    pub attribution: Option<Attribution>,
    pub min_payout: Option<i64>,
    pub auto_enroll_buyers: Option<bool>,
    pub open_signup: Option<bool>,
    pub signup_requires_approval: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub landing_url: Option<Option<String>>,
    pub link_mode: Option<LinkMode>,
}

// ------------------------------------------------------------- affiliates

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Affiliate {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub status: AffiliateStatus,
    pub code: String,
    /// `{landing}?ref={code}` or `{base_url}/r/{site_slug}/{code}`, see `Program.link_mode`.
    pub link: String,
    pub parent_id: Option<String>,
    pub parent_name: Option<String>,
    pub source: AffiliateSource,
    pub l1_value_override: Option<i64>,
    pub l2_value_override: Option<i64>,
    pub has_payout_details: bool,
    pub created_at: String,
    pub stats: Option<AffiliateStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct NewAffiliate {
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    /// Affiliate code (same site) of the parent.
    pub parent_code: Option<String>,
    /// Custom code instead of a generated one.
    pub code: Option<String>,
    pub status: Option<AffiliateStatus>,
}

/// For `l*_value_override`: `Some(None)` clears the override.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct AffiliatePatch {
    pub name: Option<String>,
    pub status: Option<AffiliateStatus>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub l1_value_override: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub l2_value_override: Option<Option<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CreatedAffiliate {
    pub affiliate: Affiliate,
    /// Contains the raw portal token; shown once.
    pub portal_url: String,
    pub share_kit: ShareKit,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct AffiliateStats {
    pub clicks: i64,
    pub unique_clicks: i64,
    pub referrals_l1: i64,
    pub referrals_l2: i64,
    pub revenue_l1: i64,
    pub pending: i64,
    pub approved: i64,
    pub paid: i64,
    pub requested: i64,
    /// approved - requested
    pub available: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Referral {
    pub conversion_id: String,
    pub level: i64,
    /// e.g. "Bu***"
    pub name_masked: String,
    pub amount_paid: i64,
    pub commission: i64,
    pub commission_status: String,
    /// completed | refunded
    pub status: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ShareKit {
    pub code: String,
    pub link: String,
    pub message: String,
    pub wa_url: String,
    pub telegram_url: String,
    pub x_url: String,
    pub friend_discount: String,
    pub commission: String,
    pub branding: bool,
}

// ------------------------------------------------------------ conversions

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ConversionInput {
    pub order_id: String,
    pub quote_id: Option<String>,
    pub amount_paid: i64,
    pub currency: Option<String>,
    pub customer: Option<CustomerInput>,
    pub code: Option<String>,
    /// JSON name is `ref`.
    pub r#ref: Option<String>,
    pub product_name: Option<String>,
    pub subtotal: Option<i64>,
    /// RFC 3339.
    pub occurred_at: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CustomerPublic {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Conversion {
    pub id: String,
    pub order_id: String,
    pub quote_id: Option<String>,
    pub customer: Option<CustomerPublic>,
    pub affiliate_id: Option<String>,
    pub affiliate_code: Option<String>,
    pub code: Option<String>,
    pub product_name: String,
    pub subtotal: i64,
    pub discount_total: i64,
    pub amount_paid: i64,
    pub currency: String,
    pub status: ConversionStatus,
    pub source: ConversionSource,
    pub over_limit: bool,
    pub occurred_at: String,
    pub created_at: String,
    pub refunded_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct ConversionResult {
    pub conversion: Conversion,
    /// false on an idempotent replay.
    pub created: bool,
    pub commissions: Vec<Commission>,
    pub share_kit: Option<ShareKit>,
    pub share_token: Option<String>,
    /// Only when the buyer's affiliate account was created now.
    pub portal_url: Option<String>,
    /// e.g. "self_referral", "promo_slots_full", "over_limit".
    pub warnings: Vec<String>,
}

// ------------------------------------------------- commissions and payouts

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Commission {
    pub id: String,
    pub conversion_id: Option<String>,
    pub affiliate_id: String,
    pub affiliate_name: String,
    pub level: i64,
    pub kind: CommissionKind,
    pub amount: i64,
    pub status: CommissionStatus,
    pub approve_at: String,
    pub payout_id: Option<String>,
    pub created_at: String,
}

/// Filter for `commissions::list`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CommissionFilter {
    pub status: Option<CommissionStatus>,
    pub affiliate_id: Option<String>,
    pub conversion_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PayoutDetails {
    /// bank | ewallet
    pub method: String,
    /// BCA, DANA, ...
    pub provider: String,
    pub account_number: String,
    pub account_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Payout {
    pub id: String,
    pub affiliate_id: String,
    pub affiliate_name: String,
    pub amount: i64,
    /// Decrypted only for owner views.
    pub destination: Option<PayoutDetails>,
    pub status: PayoutStatus,
    pub note: String,
    pub requested_at: String,
    pub decided_at: Option<String>,
}

// -------------------------------------------------- templates and webhooks

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Template {
    pub kind: TemplateKind,
    pub subject: String,
    pub body: String,
    pub enabled: bool,
    pub delay_hours: i64,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TemplateInput {
    pub subject: Option<String>,
    pub body: Option<String>,
    pub enabled: Option<bool>,
    pub delay_hours: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Rendered {
    pub subject: String,
    pub body: String,
}

/// Template variables: `{nama} {produk} {situs} {link} {kode} {diskon_teman} {komisi}
/// {portal} {sisa_slot} {jumlah} {jumlah_ajak}`. Key is the name without braces.
pub type Vars = std::collections::BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Webhook {
    pub id: String,
    pub url: String,
    pub events: Vec<String>,
    pub active: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CreatedWebhook {
    pub webhook: Webhook,
    /// `whsec_...`, shown at creation; also retrievable by the owner.
    pub secret: String,
}

// -------------------------------------------------------------------- stats

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct TopAffiliate {
    pub id: String,
    pub name: String,
    pub code: String,
    pub orders: i64,
    pub revenue: i64,
    pub commission: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PromoUsage {
    pub id: String,
    pub name: String,
    pub uses: i64,
    pub discount_total: i64,
    pub slots_remaining: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct DailyPoint {
    /// YYYY-MM-DD
    pub day: String,
    pub revenue: i64,
    pub orders: i64,
    pub clicks: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Overview {
    pub from: String,
    pub to: String,
    pub revenue: i64,
    pub orders: i64,
    pub discount_total: i64,
    pub clicks: i64,
    pub unique_clicks: i64,
    pub conversion_rate_bp: i64,
    pub commissions_pending: i64,
    pub commissions_approved: i64,
    pub commissions_paid: i64,
    pub payouts_requested: i64,
    pub top_affiliates: Vec<TopAffiliate>,
    pub promos: Vec<PromoUsage>,
    pub daily: Vec<DailyPoint>,
}

/// Counters of one worker pass.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TickReport {
    pub jobs_done: u64,
    pub jobs_failed: u64,
    pub jobs_skipped: u64,
    pub commissions_approved: u64,
    pub quotes_released: u64,
    pub jobs_requeued: u64,
}
