mod common;
use common::*;
use tular_core::{Error, Plan, time};
use tular_referral::*;

#[tokio::test]
async fn three_buyer_chain_amounts_are_exact() {
    let e = env(Plan::Pro).await;
    default_program(&e).await; // 20% L1, 5% L2
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;

    // B buys with A's code
    let r1 = record(
        &e,
        conv("O1", 1_000_000, "budi@x.test", Some(&a.affiliate.code)),
    )
    .await;
    assert!(r1.created);
    assert_eq!(r1.commissions.len(), 1);
    assert_eq!(r1.commissions[0].affiliate_id, a.affiliate.id);
    assert_eq!(r1.commissions[0].level, 1);
    assert_eq!(r1.commissions[0].amount, 200_000);
    assert_eq!(r1.commissions[0].status, CommissionStatus::Pending);
    assert!(r1.portal_url.as_deref().unwrap().contains("/a/"));
    let b_kit = r1.share_kit.clone().unwrap();
    assert!(r1.share_token.is_some());

    // B is an affiliate now, child of A
    let page = affiliates::list(&e.db, &e.ctx, None, Some("budi"), 50, None)
        .await
        .unwrap();
    assert_eq!(page.data.len(), 1);
    let b = &page.data[0];
    assert_eq!(b.parent_id.as_deref(), Some(a.affiliate.id.as_str()));
    assert_eq!(b.source, AffiliateSource::Buyer);
    assert_eq!(b.code, b_kit.code);

    // C buys with B's link code
    let r2 = record(&e, conv("O2", 500_000, "cici@x.test", Some(&b_kit.code))).await;
    assert_eq!(r2.commissions.len(), 2);
    let l1 = r2.commissions.iter().find(|c| c.level == 1).unwrap();
    let l2 = r2.commissions.iter().find(|c| c.level == 2).unwrap();
    assert_eq!(l1.affiliate_id, b.id);
    assert_eq!(l1.amount, 100_000);
    assert_eq!(l2.affiliate_id, a.affiliate.id);
    assert_eq!(l2.amount, 25_000);

    // A: L1 of B's order + L2 of C's order
    let a_comms = comms_of(&e, &a.affiliate.id).await;
    let mut amounts: Vec<i64> = a_comms.iter().map(|c| c.amount).collect();
    amounts.sort();
    assert_eq!(amounts, vec![25_000, 200_000]);

    let st = affiliates::stats(&e.db, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(st.referrals_l1, 1);
    assert_eq!(st.referrals_l2, 1);
    assert_eq!(st.revenue_l1, 1_000_000);
    assert_eq!(st.pending, 225_000);

    // `ref` works like a code
    let mut third = conv("O3", 100_000, "dedi@x.test", None);
    third.r#ref = Some(b_kit.code.to_lowercase());
    let r3 = record(&e, third).await;
    assert_eq!(
        r3.commissions.iter().find(|c| c.level == 1).unwrap().amount,
        20_000
    );

    let refs = affiliates::referrals(&e.db, &e.ctx.site.id, &a.affiliate.id, 10)
        .await
        .unwrap();
    assert!(
        refs.iter()
            .any(|r| r.level == 1 && r.name_masked == "bu***")
    );
}

#[tokio::test]
async fn self_referral_blocked_affiliate_and_l2_parent_is_buyer() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;

    // self referral by email
    let r = record(
        &e,
        conv("S1", 100_000, "ANDI@x.test", Some(&a.affiliate.code)),
    )
    .await;
    assert!(r.warnings.contains(&"self_referral".to_string()));
    assert!(r.commissions.is_empty());
    assert!(r.conversion.affiliate_id.is_none());

    // blocked affiliate earns nothing
    let blocked = new_aff(&e, "Bima", "bima@x.test", None).await;
    affiliates::update(
        &e.db,
        &e.ctx,
        &blocked.affiliate.id,
        AffiliatePatch {
            status: Some(AffiliateStatus::Blocked),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let r = record(
        &e,
        conv("S2", 100_000, "x1@x.test", Some(&blocked.affiliate.code)),
    )
    .await;
    assert!(r.warnings.contains(&"affiliate_blocked".to_string()));
    assert!(r.commissions.is_empty());
    assert!(comms_of(&e, &blocked.affiliate.id).await.is_empty());

    // L2 skipped when the parent is the buyer: child's link used by the parent herself
    let child = new_aff(&e, "Cindy", "cindy@x.test", Some(&a.affiliate.code)).await;
    assert_eq!(
        child.affiliate.parent_id.as_deref(),
        Some(a.affiliate.id.as_str())
    );
    let r = record(
        &e,
        conv("S3", 100_000, "andi@x.test", Some(&child.affiliate.code)),
    )
    .await;
    assert_eq!(r.commissions.len(), 1, "{:?}", r.commissions);
    assert_eq!(r.commissions[0].affiliate_id, child.affiliate.id);
    assert_eq!(r.commissions[0].level, 1);
    // she already is an affiliate: kit but no new portal
    assert!(r.portal_url.is_none());
    assert!(r.share_kit.is_some());
}

#[tokio::test]
async fn idempotent_order_id() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let first = record(
        &e,
        conv("DUP", 100_000, "b@x.test", Some(&a.affiliate.code)),
    )
    .await;
    let again = record(
        &e,
        conv("DUP", 100_000, "b@x.test", Some(&a.affiliate.code)),
    )
    .await;
    assert!(first.created && !again.created);
    assert_eq!(first.conversion.id, again.conversion.id);
    assert_eq!(again.commissions.len(), 1);
    assert!(again.warnings.is_empty());
    let diff = record(&e, conv("DUP", 999, "b@x.test", Some(&a.affiliate.code))).await;
    assert!(!diff.created);
    assert!(
        diff.warnings
            .contains(&"order_id_replayed_with_different_payload".to_string())
    );
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM commissions WHERE site_id = ?")
        .bind(&e.ctx.site.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(n, 1);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = 'send_email'")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(n, 1, "no second thank-you email on replay");
}

#[tokio::test]
async fn refund_reverses_pending_and_twice_conflicts() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let r = record(
        &e,
        conv("R1", 1_000_000, "b@x.test", Some(&a.affiliate.code)),
    )
    .await;
    let cid = r.conversion.id.clone();
    let refunded = conversions::refund(&e.db, &e.ctx, &cid).await.unwrap();
    assert_eq!(refunded.status, ConversionStatus::Refunded);
    assert!(refunded.refunded_at.is_some());
    let comms = comms_of(&e, &a.affiliate.id).await;
    assert_eq!(comms.len(), 1);
    assert_eq!(comms[0].status, CommissionStatus::Reversed);
    let st = affiliates::stats(&e.db, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(
        (
            st.pending,
            st.approved,
            st.paid,
            st.referrals_l1,
            st.revenue_l1
        ),
        (0, 0, 0, 0, 0)
    );
    assert!(matches!(
        conversions::refund(&e.db, &e.ctx, &cid).await,
        Err(Error::Conflict(_))
    ));
}

#[tokio::test]
async fn refund_after_paid_creates_negative_adjustment() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let r = record(
        &e,
        conv("P1", 1_000_000, "b@x.test", Some(&a.affiliate.code)),
    )
    .await;
    assert_eq!(
        commissions::approve_due(&e.db, time::now() + 15 * DAY)
            .await
            .unwrap(),
        1
    );
    affiliates::set_payout_details(
        &e.db,
        &e.secrets,
        &e.ctx.site.id,
        &a.affiliate.id,
        details(),
    )
    .await
    .unwrap();
    let p = payouts::request(&e.db, &e.cfg, &e.secrets, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(p.amount, 200_000);
    payouts::mark_paid(&e.db, &e.ctx, &p.id, "transfer BCA")
        .await
        .unwrap();
    conversions::refund(&e.db, &e.ctx, &r.conversion.id)
        .await
        .unwrap();

    let comms = comms_of(&e, &a.affiliate.id).await;
    let adj = comms
        .iter()
        .find(|c| c.kind == CommissionKind::Adjustment)
        .unwrap();
    assert_eq!(adj.amount, -200_000);
    assert_eq!(adj.status, CommissionStatus::Approved);
    assert_eq!(adj.conversion_id.as_deref(), Some(r.conversion.id.as_str()));
    let orig = comms
        .iter()
        .find(|c| c.kind == CommissionKind::Commission)
        .unwrap();
    assert_eq!(orig.status, CommissionStatus::Paid);

    let st = affiliates::stats(&e.db, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(st.paid, 200_000);
    assert_eq!(st.approved, -200_000);
    assert_eq!(st.available, -200_000);
    // negative balance cannot be paid out
    assert!(matches!(
        payouts::request(&e.db, &e.cfg, &e.secrets, &e.ctx.site.id, &a.affiliate.id).await,
        Err(Error::Validation { .. })
    ));
    // the next sale first has to pay off the adjustment: 300000 commission - 200000
    let r2 = record(
        &e,
        conv("P2", 1_500_000, "c@x.test", Some(&a.affiliate.code)),
    )
    .await;
    assert_eq!(r2.commissions[0].amount, 300_000);
    commissions::approve_due(&e.db, time::now() + 30 * DAY)
        .await
        .unwrap();
    let st = affiliates::stats(&e.db, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(st.available, 100_000);
    let p2 = payouts::request(&e.db, &e.cfg, &e.secrets, &e.ctx.site.id, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(p2.amount, 100_000);
}

#[tokio::test]
async fn approve_due_respects_hold_days() {
    let e = env(Plan::Pro).await;
    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            hold_days: Some(7),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let r = record(&e, conv("H1", 100_000, "b@x.test", Some(&a.affiliate.code))).await;
    let approve_at = time::parse_rfc3339(&r.commissions[0].approve_at).unwrap();
    let occurred = time::parse_rfc3339(&r.conversion.occurred_at).unwrap();
    assert_eq!(approve_at - occurred, 7 * DAY);
    assert_eq!(
        commissions::approve_due(&e.db, occurred + 6 * DAY)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        commissions::approve_due(&e.db, occurred + 7 * DAY)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        commissions::approve_due(&e.db, occurred + 8 * DAY)
            .await
            .unwrap(),
        0
    );
    let page = commissions::list(
        &e.db,
        &e.ctx,
        CommissionFilter {
            status: Some(CommissionStatus::Approved),
            ..Default::default()
        },
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(page.data.len(), 1);
}

#[tokio::test]
async fn payout_rules_and_transitions() {
    let e = env(Plan::Pro).await;
    default_program(&e).await; // min payout 50000
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let site = &e.ctx.site.id;
    // 100000 order -> 20000 commission: below min
    record(
        &e,
        conv("Q1", 100_000, "b1@x.test", Some(&a.affiliate.code)),
    )
    .await;
    commissions::approve_due(&e.db, time::now() + 15 * DAY)
        .await
        .unwrap();
    // no details yet
    assert!(matches!(
        payouts::request(&e.db, &e.cfg, &e.secrets, site, &a.affiliate.id).await,
        Err(Error::Validation { .. })
    ));
    affiliates::set_payout_details(&e.db, &e.secrets, site, &a.affiliate.id, details())
        .await
        .unwrap();
    assert!(matches!(
        payouts::request(&e.db, &e.cfg, &e.secrets, site, &a.affiliate.id).await,
        Err(Error::Validation { .. })
    ));
    // add 40000 more -> 60000 available
    record(
        &e,
        conv("Q2", 200_000, "b2@x.test", Some(&a.affiliate.code)),
    )
    .await;
    commissions::approve_due(&e.db, time::now() + 15 * DAY)
        .await
        .unwrap();
    let st = affiliates::stats(&e.db, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(
        (st.approved, st.available, st.requested),
        (60_000, 60_000, 0)
    );

    let p = payouts::request(&e.db, &e.cfg, &e.secrets, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(p.amount, 60_000);
    assert_eq!(p.status, PayoutStatus::Requested);
    assert_eq!(p.destination.as_ref().unwrap().account_number, "1234567890");
    let st = affiliates::stats(&e.db, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(
        (st.approved, st.requested, st.available),
        (60_000, 60_000, 0)
    );

    // reject: back to approved, unlinked
    let rej = payouts::reject(&e.db, &e.ctx, &p.id, "rekening salah")
        .await
        .unwrap();
    assert_eq!(rej.status, PayoutStatus::Rejected);
    assert_eq!(rej.note, "rekening salah");
    assert!(rej.decided_at.is_some());
    let comms = comms_of(&e, &a.affiliate.id).await;
    assert!(
        comms
            .iter()
            .all(|c| c.status == CommissionStatus::Approved && c.payout_id.is_none())
    );
    assert!(matches!(
        payouts::reject(&e.db, &e.ctx, &p.id, "").await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        payouts::mark_paid(&e.db, &e.ctx, &p.id, "").await,
        Err(Error::Conflict(_))
    ));

    // request again and pay
    let p2 = payouts::request(&e.db, &e.cfg, &e.secrets, site, &a.affiliate.id)
        .await
        .unwrap();
    let paid = payouts::mark_paid(&e.db, &e.ctx, &p2.id, "BCA 12/12")
        .await
        .unwrap();
    assert_eq!(paid.status, PayoutStatus::Paid);
    let comms = comms_of(&e, &a.affiliate.id).await;
    assert!(comms.iter().all(|c| c.status == CommissionStatus::Paid));
    let st = affiliates::stats(&e.db, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(
        (st.paid, st.approved, st.requested, st.available),
        (60_000, 0, 0, 0)
    );
    assert!(matches!(
        payouts::mark_paid(&e.db, &e.ctx, &p2.id, "").await,
        Err(Error::Conflict(_))
    ));

    // email + webhook jobs for payout.paid
    let mails: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE kind = 'send_email' AND payload LIKE '%payout_paid_email%'",
    )
    .fetch_one(&e.db.read)
    .await
    .unwrap();
    assert_eq!(mails, 1);

    // listings
    let all = payouts::list(&e.db, &e.ctx, None, 10, None).await.unwrap();
    assert_eq!(all.data.len(), 2);
    assert!(all.data.iter().all(|p| p.destination.is_none()));
    let owner = payouts::list_with_destination(
        &e.db,
        &e.secrets,
        &e.ctx,
        Some(PayoutStatus::Paid),
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(owner.data.len(), 1);
    assert_eq!(owner.data[0].destination.as_ref().unwrap().provider, "BCA");
    assert_eq!(
        payouts::list_for_affiliate(&e.db, site, &a.affiliate.id)
            .await
            .unwrap()
            .len(),
        2
    );

    // payout details are encrypted at rest
    let enc: String = sqlx::query_scalar("SELECT payout_details_enc FROM affiliates WHERE id = ?")
        .bind(&a.affiliate.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert!(!enc.contains("1234567890") && !enc.contains("BCA"));
    let dest: String = sqlx::query_scalar("SELECT destination_enc FROM payouts WHERE id = ?")
        .bind(&p2.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert!(!dest.contains("1234567890"));
}

#[tokio::test]
async fn refund_during_pending_payout_shrinks_request() {
    let e = env(Plan::Pro).await;
    default_program(&e).await;
    let site = &e.ctx.site.id;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let r1 = record(
        &e,
        conv("W1", 500_000, "b1@x.test", Some(&a.affiliate.code)),
    )
    .await; // 100000
    record(
        &e,
        conv("W2", 500_000, "b2@x.test", Some(&a.affiliate.code)),
    )
    .await; // 100000
    commissions::approve_due(&e.db, time::now() + 15 * DAY)
        .await
        .unwrap();
    affiliates::set_payout_details(&e.db, &e.secrets, site, &a.affiliate.id, details())
        .await
        .unwrap();
    let p = payouts::request(&e.db, &e.cfg, &e.secrets, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(p.amount, 200_000);
    conversions::refund(&e.db, &e.ctx, &r1.conversion.id)
        .await
        .unwrap();
    let now = payouts::get_with_destination(&e.db, &e.secrets, &e.ctx, &p.id)
        .await
        .unwrap();
    assert_eq!(now.amount, 100_000);
    assert_eq!(now.status, PayoutStatus::Requested);
    let st = affiliates::stats(&e.db, site, &a.affiliate.id)
        .await
        .unwrap();
    assert_eq!(
        (st.approved, st.requested, st.available),
        (100_000, 100_000, 0)
    );
}

#[tokio::test]
async fn paused_or_missing_program_gives_no_commissions() {
    let e = env(Plan::Pro).await;
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    // no program at all
    let r = record(&e, conv("N1", 100_000, "b@x.test", Some(&a.affiliate.code))).await;
    assert!(r.commissions.is_empty());
    assert_eq!(
        r.conversion.affiliate_id.as_deref(),
        Some(a.affiliate.id.as_str())
    );
    assert!(r.share_kit.is_none());
    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            status: Some(ProgramStatus::Paused),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let r = record(&e, conv("N2", 100_000, "c@x.test", Some(&a.affiliate.code))).await;
    assert!(r.commissions.is_empty());
    assert!(r.share_kit.is_none());
}

#[tokio::test]
async fn program_upsert_validates_and_keeps_fields() {
    let e = env(Plan::Pro).await;
    assert!(program::get(&e.db, &e.ctx).await.unwrap().is_none());
    let p = program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            l1_value: Some(1500),
            buyer_discount_max: Some(Some(50_000)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (p.l1_value, p.l2_value, p.hold_days, p.buyer_discount_max),
        (1500, 500, 14, Some(50_000))
    );
    let p = program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            buyer_discount_max: Some(None),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!((p.l1_value, p.buyer_discount_max), (1500, None));
    assert!(matches!(
        program::upsert(
            &e.db,
            &e.ctx,
            ProgramInput {
                l1_value: Some(10_001),
                ..Default::default()
            }
        )
        .await,
        Err(Error::Validation { .. })
    ));
    // the failed upsert did not change anything
    assert_eq!(
        program::get(&e.db, &e.ctx).await.unwrap().unwrap().l1_value,
        1500
    );
}

#[tokio::test]
async fn customer_upsert_and_fixed_commission_and_overrides() {
    let e = env(Plan::Pro).await;
    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            l1_type: Some(RateType::Fixed),
            l1_value: Some(15_000),
            l2_value: Some(0),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let a = new_aff(&e, "Andi", "andi@x.test", None).await;
    let r = record(&e, conv("F1", 400_000, "b@x.test", Some(&a.affiliate.code))).await;
    assert_eq!(r.commissions[0].amount, 15_000);
    // override as percent on a percent program
    program::upsert(
        &e.db,
        &e.ctx,
        ProgramInput {
            l1_type: Some(RateType::Percent),
            l1_value: Some(1000),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    affiliates::update(
        &e.db,
        &e.ctx,
        &a.affiliate.id,
        AffiliatePatch {
            l1_value_override: Some(Some(3000)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let r = record(&e, conv("F2", 100_000, "c@x.test", Some(&a.affiliate.code))).await;
    assert_eq!(r.commissions[0].amount, 30_000);
    // same buyer by phone later: one customer record, same affiliate
    let mut again = conv("F3", 100_000, "b@x.test", Some(&a.affiliate.code));
    again.customer.as_mut().unwrap().phone = Some("0812-3456-7890".into());
    record(&e, again).await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM customers WHERE site_id = ?")
        .bind(&e.ctx.site.id)
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(n, 2);
    let phone: Option<String> =
        sqlx::query_scalar("SELECT phone FROM customers WHERE email = 'b@x.test'")
            .fetch_one(&e.db.read)
            .await
            .unwrap();
    assert_eq!(phone.as_deref(), Some("6281234567890"));
}
