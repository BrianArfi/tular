//! DTOs of the promo engine (contract section 5). Timestamps cross the API as RFC 3339 strings.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum PromoKind {
    Auto,
    Code,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum DiscountType {
    Percent,
    Fixed,
    FixedPrice,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum PromoStatus {
    Active,
    Paused,
    Archived,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum CodeKind {
    Promo,
    Affiliate,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema, sqlx::Type,
)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum CodeStatus {
    Active,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Promo {
    pub id: String,
    pub site_id: String,
    pub name: String,
    pub kind: PromoKind,
    pub discount_type: DiscountType,
    pub value: i64,
    pub max_discount: Option<i64>,
    pub min_subtotal: i64,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub slots_total: Option<i64>,
    pub slots_used: i64,
    pub slots_held: i64,
    pub slots_remaining: Option<i64>,
    pub per_customer_limit: Option<i64>,
    pub product_skus: Vec<String>,
    pub stackable: bool,
    pub priority: i64,
    pub status: PromoStatus,
    /// First 20 promo codes.
    pub codes: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct NewPromo {
    pub name: String,
    pub kind: PromoKind,
    pub discount_type: DiscountType,
    pub value: i64,
    pub max_discount: Option<i64>,
    pub min_subtotal: Option<i64>,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub slots_total: Option<i64>,
    pub per_customer_limit: Option<i64>,
    pub product_skus: Option<Vec<String>>,
    /// Default true.
    pub stackable: Option<bool>,
    /// Default 100.
    pub priority: Option<i64>,
    /// For `kind = code`: create this code immediately.
    pub code: Option<String>,
}

/// Partial update. For nullable columns `Some(None)` clears the value.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PromoPatch {
    pub name: Option<String>,
    pub kind: Option<PromoKind>,
    pub discount_type: Option<DiscountType>,
    pub value: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub max_discount: Option<Option<i64>>,
    pub min_subtotal: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub starts_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub ends_at: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub slots_total: Option<Option<i64>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "tular_core::double_option"
    )]
    pub per_customer_limit: Option<Option<i64>>,
    pub product_skus: Option<Vec<String>>,
    pub stackable: Option<bool>,
    pub priority: Option<i64>,
    pub status: Option<PromoStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Slots {
    pub promo_id: String,
    pub name: String,
    pub slots_total: Option<i64>,
    pub slots_used: i64,
    pub slots_held: i64,
    pub remaining: Option<i64>,
    pub status: PromoStatus,
    pub ends_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct PromoStats {
    pub promo_id: String,
    pub uses: i64,
    pub discount_total: i64,
    pub revenue: i64,
    pub slots: Slots,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct Code {
    pub id: String,
    pub code: String,
    pub kind: CodeKind,
    pub promo_id: Option<String>,
    pub affiliate_id: Option<String>,
    pub max_uses: Option<i64>,
    pub uses: i64,
    pub status: CodeStatus,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct NewCodes {
    pub promo_id: String,
    pub code: Option<String>,
    /// Bulk generation, 1..=1000 (more than 1 needs the BulkCodes plan feature).
    pub count: Option<i64>,
    pub prefix: Option<String>,
    pub max_uses: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct QuoteItem {
    pub sku: Option<String>,
    pub name: Option<String>,
    pub unit_price: Option<i64>,
    /// Default 1.
    pub qty: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct CustomerInput {
    pub email: Option<String>,
    pub phone: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct QuoteInput {
    pub items: Option<Vec<QuoteItem>>,
    pub subtotal: Option<i64>,
    pub code: Option<String>,
    /// JSON name is `ref`.
    pub r#ref: Option<String>,
    pub customer: Option<CustomerInput>,
    pub checkout_ref: Option<String>,
    pub reserve: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiscountSource {
    Auto,
    Code,
    Referral,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct AppliedDiscount {
    pub source: DiscountSource,
    pub promo_id: Option<String>,
    pub code: Option<String>,
    pub name: String,
    pub amount: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    NotFound,
    Inactive,
    NotStarted,
    Expired,
    SlotsFull,
    MinSubtotal,
    PerCustomerLimit,
    MaxUses,
    SelfReferral,
    ScopeMismatch,
    NotStackable,
    ProgramInactive,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct RejectedCode {
    pub code: String,
    pub reason: RejectReason,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct QuoteLine {
    pub sku: Option<String>,
    pub name: String,
    pub unit_price: i64,
    pub qty: i64,
    pub line_total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, JsonSchema)]
pub struct QuoteResult {
    pub quote_id: Option<String>,
    pub expires_at: Option<String>,
    pub currency: String,
    pub lines: Vec<QuoteLine>,
    pub subtotal: i64,
    pub discounts: Vec<AppliedDiscount>,
    pub discount_total: i64,
    pub total: i64,
    pub affiliate_code: Option<String>,
    pub rejected: Vec<RejectedCode>,
    pub slots: Vec<Slots>,
    pub formatted_total: String,
}

/// Result of committing a held quote. Internal type (not part of the HTTP schema).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommittedQuote {
    pub quote_id: String,
    /// `(promo_id, amount)` per promo that applied.
    pub promo_amounts: Vec<(String, i64)>,
    pub code_id: Option<String>,
    pub affiliate_id: Option<String>,
    pub subtotal: i64,
    pub discount_total: i64,
    pub total: i64,
}

/// Result of `pricing::evaluate_for_conversion` (a conversion without a quote).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionEval {
    /// `(promo_id, amount)`.
    pub promo_amounts: Vec<(String, i64)>,
    pub code_id: Option<String>,
    pub affiliate_id: Option<String>,
    pub subtotal: i64,
    pub discount_total: i64,
    pub total: i64,
    /// e.g. "promo_slots_full", "code_not_found".
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteMode {
    Preview,
    Reserve,
}

/// A code with its (optional) promo row, as found by `codes::resolve`.
#[derive(Debug, Clone)]
pub struct ResolvedCode {
    pub code: Code,
    pub promo: Option<PromoRow>,
    pub affiliate_id: Option<String>,
}

/// Raw `promos` table row (timestamps as unix seconds, JSON decoded).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PromoRow {
    pub id: String,
    pub site_id: String,
    pub name: String,
    pub kind: PromoKind,
    pub discount_type: DiscountType,
    pub value: i64,
    pub max_discount: Option<i64>,
    pub min_subtotal: i64,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
    pub slots_total: Option<i64>,
    pub slots_used: i64,
    pub per_customer_limit: Option<i64>,
    #[sqlx(json)]
    pub product_skus: Vec<String>,
    pub stackable: bool,
    pub priority: i64,
    pub status: PromoStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Raw `codes` table row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CodeRow {
    pub id: String,
    pub site_id: String,
    pub code: String,
    pub kind: CodeKind,
    pub promo_id: Option<String>,
    pub affiliate_id: Option<String>,
    pub max_uses: Option<i64>,
    pub uses: i64,
    pub status: CodeStatus,
    pub created_at: i64,
}

impl From<CodeRow> for Code {
    fn from(r: CodeRow) -> Self {
        Code {
            id: r.id,
            code: r.code,
            kind: r.kind,
            promo_id: r.promo_id,
            affiliate_id: r.affiliate_id,
            max_uses: r.max_uses,
            uses: r.uses,
            status: r.status,
            created_at: tular_core::time::to_rfc3339(r.created_at),
        }
    }
}

impl PromoKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            PromoKind::Auto => "auto",
            PromoKind::Code => "code",
        }
    }
}

impl DiscountType {
    pub fn as_str(&self) -> &'static str {
        match self {
            DiscountType::Percent => "percent",
            DiscountType::Fixed => "fixed",
            DiscountType::FixedPrice => "fixed_price",
        }
    }
}

impl PromoStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            PromoStatus::Active => "active",
            PromoStatus::Paused => "paused",
            PromoStatus::Archived => "archived",
        }
    }
}

impl CodeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CodeKind::Promo => "promo",
            CodeKind::Affiliate => "affiliate",
        }
    }
}

impl CodeStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            CodeStatus::Active => "active",
            CodeStatus::Disabled => "disabled",
        }
    }
}
