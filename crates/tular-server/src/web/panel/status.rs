//! Status words for the panel in the reader's language. Tones come from `web::labels`, so the
//! badge colours stay in one place; only the text is translated here (`panel.status.*`).
use crate::web::labels;
use tular_core::Tr;
use tular_promo::PromoStatus;
use tular_referral::{
    AffiliateStatus, CommissionStatus, ConversionStatus, PayoutStatus, ProgramStatus,
};

/// (translated label, badge tone)
pub type Label = (String, &'static str);

fn make(tr: Tr, key: &str, tone: &'static str) -> Label {
    (tr.t(&format!("panel.status.{key}")), tone)
}

pub fn commission(tr: Tr, s: CommissionStatus) -> Label {
    let key = match s {
        CommissionStatus::Pending => "commission_pending",
        CommissionStatus::Approved => "commission_approved",
        CommissionStatus::Paid => "paid",
        CommissionStatus::Reversed => "reversed",
    };
    make(tr, key, labels::commission(s).1)
}

pub fn payout(tr: Tr, s: PayoutStatus) -> Label {
    let key = match s {
        PayoutStatus::Requested => "requested",
        PayoutStatus::Paid => "paid",
        PayoutStatus::Rejected => "rejected",
    };
    make(tr, key, labels::payout(s).1)
}

pub fn conversion(tr: Tr, s: ConversionStatus) -> Label {
    let key = match s {
        ConversionStatus::Completed => "completed",
        ConversionStatus::Refunded => "refunded",
    };
    make(tr, key, labels::conversion(s).1)
}

pub fn affiliate(tr: Tr, s: AffiliateStatus) -> Label {
    let key = match s {
        AffiliateStatus::Active => "active",
        AffiliateStatus::Pending => "pending",
        AffiliateStatus::Blocked => "blocked",
    };
    make(tr, key, labels::affiliate(s).1)
}

pub fn promo(tr: Tr, s: PromoStatus) -> Label {
    let key = match s {
        PromoStatus::Active => "active",
        PromoStatus::Paused => "paused",
        PromoStatus::Archived => "archived",
    };
    make(tr, key, labels::promo(s).1)
}

#[allow(dead_code)]
pub fn program(tr: Tr, s: ProgramStatus) -> Label {
    let key = match s {
        ProgramStatus::Active => "active",
        ProgramStatus::Paused => "paused",
    };
    make(tr, key, labels::program(s).1)
}

/// Promo and affiliate codes only know on or off.
pub fn code(tr: Tr, active: bool) -> Label {
    make(
        tr,
        if active { "active" } else { "disabled" },
        labels::code(active).1,
    )
}

/// Raw status strings from the referral crate (`Referral.status`, `commission_status`).
pub fn referral(tr: Tr, status: &str, commission_status: &str) -> Label {
    if status == "refunded" {
        return conversion(tr, ConversionStatus::Refunded);
    }
    match commission_status {
        "pending" => commission(tr, CommissionStatus::Pending),
        "approved" => commission(tr, CommissionStatus::Approved),
        "paid" => commission(tr, CommissionStatus::Paid),
        "reversed" => commission(tr, CommissionStatus::Reversed),
        _ => make(tr, "unknown", "slate"),
    }
}
