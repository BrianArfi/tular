//! One place that turns every status enum into an Indonesian label and a badge tone.
//! Templates never print a raw status word; they get `(label, tone)` from here.
//! Tones match `ui::badge`: slate | green | amber | red | blue.

use tular_promo::PromoStatus;
use tular_referral::{
    AffiliateStatus, CommissionStatus, ConversionStatus, PayoutStatus, ProgramStatus,
};

pub type Label = (&'static str, &'static str);

pub fn commission(s: CommissionStatus) -> Label {
    match s {
        CommissionStatus::Pending => ("Tertahan", "amber"),
        CommissionStatus::Approved => ("Siap cair", "blue"),
        CommissionStatus::Paid => ("Dibayar", "green"),
        CommissionStatus::Reversed => ("Batal", "slate"),
    }
}

pub fn payout(s: PayoutStatus) -> Label {
    match s {
        PayoutStatus::Requested => ("Diajukan", "amber"),
        PayoutStatus::Paid => ("Dibayar", "green"),
        PayoutStatus::Rejected => ("Ditolak", "red"),
    }
}

pub fn conversion(s: ConversionStatus) -> Label {
    match s {
        ConversionStatus::Completed => ("Selesai", "green"),
        ConversionStatus::Refunded => ("Refund", "slate"),
    }
}

pub fn affiliate(s: AffiliateStatus) -> Label {
    match s {
        AffiliateStatus::Active => ("Aktif", "green"),
        AffiliateStatus::Pending => ("Menunggu", "amber"),
        AffiliateStatus::Blocked => ("Diblokir", "red"),
    }
}

pub fn promo(s: PromoStatus) -> Label {
    match s {
        PromoStatus::Active => ("Aktif", "green"),
        PromoStatus::Paused => ("Jeda", "amber"),
        PromoStatus::Archived => ("Arsip", "slate"),
    }
}

pub fn program(s: ProgramStatus) -> Label {
    match s {
        ProgramStatus::Active => ("Aktif", "green"),
        ProgramStatus::Paused => ("Jeda", "amber"),
    }
}

/// Promo and affiliate codes only know on or off.
pub fn code(active: bool) -> Label {
    if active {
        ("Aktif", "green")
    } else {
        ("Nonaktif", "slate")
    }
}

/// Background job states (`jobs.status`), for any screen that shows them.
pub fn job(raw: &str) -> Label {
    match raw {
        "queued" => ("Antre", "slate"),
        "running" => ("Jalan", "blue"),
        "done" => ("Selesai", "green"),
        "failed" => ("Gagal", "red"),
        "skipped" => ("Dilewati", "amber"),
        _ => ("Tidak dikenal", "slate"),
    }
}

/// Raw status strings as the referral crate hands them over (`Referral.commission_status`,
/// `Referral.status`): a refunded order wins over whatever the commission says.
pub fn referral(status: &str, commission_status: &str) -> Label {
    if status == "refunded" {
        return conversion(ConversionStatus::Refunded);
    }
    match commission_status {
        "pending" => commission(CommissionStatus::Pending),
        "approved" => commission(CommissionStatus::Approved),
        "paid" => commission(CommissionStatus::Paid),
        "reversed" => commission(CommissionStatus::Reversed),
        _ => ("Tidak dikenal", "slate"),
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
    }
}
