//! One place that turns every status enum into an Indonesian (default) or English label and a badge tone.
//! Templates never print a raw status word; they get `(label, tone)` from here.
//! Tones match `ui::badge`: slate | green | amber | red | blue.

use tular_core::Locale;
use tular_promo::PromoStatus;
use tular_referral::{
    AffiliateStatus, CommissionStatus, ConversionStatus, PayoutStatus, ProgramStatus,
};

pub type Label = (&'static str, &'static str);

/// Pick the word for a language. Labels are static text, so they live here and not in the
/// JSON catalogs (which hand out strings tied to the key, not to 'static).
fn pick(l: Locale, id: &'static str, en: &'static str) -> &'static str {
    match l {
        Locale::Id => id,
        Locale::En => en,
    }
}

pub fn commission(s: CommissionStatus) -> Label {
    commission_l(Locale::Id, s)
}

pub fn commission_l(l: Locale, s: CommissionStatus) -> Label {
    match s {
        CommissionStatus::Pending => (pick(l, "Tertahan", "On hold"), "amber"),
        CommissionStatus::Approved => (pick(l, "Siap cair", "Ready to pay"), "blue"),
        CommissionStatus::Paid => (pick(l, "Dibayar", "Paid"), "green"),
        CommissionStatus::Reversed => (pick(l, "Batal", "Cancelled"), "slate"),
    }
}

pub fn payout(s: PayoutStatus) -> Label {
    payout_l(Locale::Id, s)
}

pub fn payout_l(l: Locale, s: PayoutStatus) -> Label {
    match s {
        PayoutStatus::Requested => (pick(l, "Diajukan", "Requested"), "amber"),
        PayoutStatus::Paid => (pick(l, "Dibayar", "Paid"), "green"),
        PayoutStatus::Rejected => (pick(l, "Ditolak", "Rejected"), "red"),
    }
}

pub fn conversion(s: ConversionStatus) -> Label {
    conversion_l(Locale::Id, s)
}

pub fn conversion_l(l: Locale, s: ConversionStatus) -> Label {
    match s {
        ConversionStatus::Completed => (pick(l, "Selesai", "Completed"), "green"),
        ConversionStatus::Refunded => (pick(l, "Refund", "Refunded"), "slate"),
    }
}

pub fn affiliate(s: AffiliateStatus) -> Label {
    affiliate_l(Locale::Id, s)
}

pub fn affiliate_l(l: Locale, s: AffiliateStatus) -> Label {
    match s {
        AffiliateStatus::Active => (pick(l, "Aktif", "Active"), "green"),
        AffiliateStatus::Pending => (pick(l, "Menunggu", "Pending"), "amber"),
        AffiliateStatus::Blocked => (pick(l, "Diblokir", "Blocked"), "red"),
    }
}

pub fn promo(s: PromoStatus) -> Label {
    promo_l(Locale::Id, s)
}

pub fn promo_l(l: Locale, s: PromoStatus) -> Label {
    match s {
        PromoStatus::Active => (pick(l, "Aktif", "Active"), "green"),
        PromoStatus::Paused => (pick(l, "Jeda", "Paused"), "amber"),
        PromoStatus::Archived => (pick(l, "Arsip", "Archived"), "slate"),
    }
}

pub fn program(s: ProgramStatus) -> Label {
    program_l(Locale::Id, s)
}

pub fn program_l(l: Locale, s: ProgramStatus) -> Label {
    match s {
        ProgramStatus::Active => (pick(l, "Aktif", "Active"), "green"),
        ProgramStatus::Paused => (pick(l, "Jeda", "Paused"), "amber"),
    }
}

/// Promo and affiliate codes only know on or off.
pub fn code(active: bool) -> Label {
    code_l(Locale::Id, active)
}

pub fn code_l(l: Locale, active: bool) -> Label {
    if active {
        (pick(l, "Aktif", "Active"), "green")
    } else {
        (pick(l, "Nonaktif", "Inactive"), "slate")
    }
}

/// Background job states (`jobs.status`), for any screen that shows them.
pub fn job(raw: &str) -> Label {
    job_l(Locale::Id, raw)
}

pub fn job_l(l: Locale, raw: &str) -> Label {
    match raw {
        "queued" => (pick(l, "Antre", "Queued"), "slate"),
        "running" => (pick(l, "Jalan", "Running"), "blue"),
        "done" => (pick(l, "Selesai", "Done"), "green"),
        "failed" => (pick(l, "Gagal", "Failed"), "red"),
        "skipped" => (pick(l, "Dilewati", "Skipped"), "amber"),
        _ => (pick(l, "Tidak dikenal", "Unknown"), "slate"),
    }
}

/// Raw status strings as the referral crate hands them over (`Referral.commission_status`,
/// `Referral.status`): a refunded order wins over whatever the commission says.
pub fn referral(status: &str, commission_status: &str) -> Label {
    referral_l(Locale::Id, status, commission_status)
}

pub fn referral_l(l: Locale, status: &str, commission_status: &str) -> Label {
    if status == "refunded" {
        return conversion_l(l, ConversionStatus::Refunded);
    }
    match commission_status {
        "pending" => commission_l(l, CommissionStatus::Pending),
        "approved" => commission_l(l, CommissionStatus::Approved),
        "paid" => commission_l(l, CommissionStatus::Paid),
        "reversed" => commission_l(l, CommissionStatus::Reversed),
        _ => (pick(l, "Tidak dikenal", "Unknown"), "slate"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_indonesian_and_complete() {
        assert_eq!(commission(CommissionStatus::Pending).0, "Tertahan");
        assert_eq!(commission(CommissionStatus::Approved).0, "Siap cair");
        assert_eq!(commission(CommissionStatus::Paid).0, "Dibayar");
        assert_eq!(commission(CommissionStatus::Reversed).0, "Batal");
        assert_eq!(payout(PayoutStatus::Requested).0, "Diajukan");
        assert_eq!(payout(PayoutStatus::Paid).0, "Dibayar");
        assert_eq!(payout(PayoutStatus::Rejected).0, "Ditolak");
        assert_eq!(conversion(ConversionStatus::Completed).0, "Selesai");
        assert_eq!(conversion(ConversionStatus::Refunded).0, "Refund");
        assert_eq!(affiliate(AffiliateStatus::Pending).0, "Menunggu");
        assert_eq!(affiliate(AffiliateStatus::Active).0, "Aktif");
        assert_eq!(affiliate(AffiliateStatus::Blocked).0, "Diblokir");
        assert_eq!(promo(PromoStatus::Active).0, "Aktif");
        assert_eq!(promo(PromoStatus::Paused).0, "Jeda");
        assert_eq!(promo(PromoStatus::Archived).0, "Arsip");
        assert_eq!(program(ProgramStatus::Paused).0, "Jeda");
        assert_eq!(job("failed").0, "Gagal");
        assert_eq!(referral("completed", "pending").0, "Tertahan");
        assert_eq!(referral("refunded", "reversed").0, "Refund");
        assert_eq!(
            commission_l(Locale::En, CommissionStatus::Pending).0,
            "On hold"
        );
        assert_eq!(payout_l(Locale::En, PayoutStatus::Rejected).0, "Rejected");
        assert_eq!(referral_l(Locale::En, "refunded", "paid").0, "Refunded");
        assert_eq!(
            affiliate_l(Locale::En, AffiliateStatus::Pending).0,
            "Pending"
        );
    }
}
