mod common;
use common::*;
use tular_core::{Error, KeyKind, Plan, products::ProductInput, time};
use tular_promo::{
    CodeKind, CodeStatus, DiscountSource, DiscountType::*, NewCodes, PromoKind::*, PromoPatch,
    PromoStatus, QuoteInput, QuoteMode, RejectReason, codes, pricing, promos,
};

fn rejected(r: &tular_promo::QuoteResult) -> Vec<RejectReason> {
    r.rejected.iter().map(|x| x.reason).collect()
}

async fn preview(e: &Env, input: QuoteInput) -> tular_promo::QuoteResult {
    pricing::quote(&e.db, &e.cfg, &e.ctx, input, QuoteMode::Preview)
        .await
        .unwrap()
}

fn new_codes(promo_id: &str, code: Option<&str>, count: Option<i64>) -> NewCodes {
    NewCodes {
        promo_id: promo_id.into(),
        code: code.map(Into::into),
        count,
        prefix: None,
        max_uses: None,
    }
}

#[tokio::test]
async fn no_promo_means_no_discount() {
    let e = env().await;
    let r = preview(&e, subtotal(499_000)).await;
    assert_eq!(r.subtotal, 499_000);
    assert_eq!(r.total, 499_000);
    assert!(r.discounts.is_empty());
    assert_eq!(r.formatted_total, "Rp499.000");
    assert!(r.quote_id.is_none());
}

#[tokio::test]
async fn percent_discount() {
    let e = env().await;
    mk(&e, promo("Diskon 10", Auto, Percent, 1000)).await;
    let r = preview(&e, subtotal(199_000)).await;
    assert_eq!(r.discount_total, 19_900);
    assert_eq!(r.total, 179_100);
    assert_eq!(r.discounts[0].source, DiscountSource::Auto);
}

#[tokio::test]
async fn percent_with_cap() {
    let e = env().await;
    let mut p = promo("Setengah", Auto, Percent, 5000);
    p.max_discount = Some(20_000);
    mk(&e, p).await;
    assert_eq!(preview(&e, subtotal(100_000)).await.discount_total, 20_000);
    assert_eq!(preview(&e, subtotal(30_000)).await.discount_total, 15_000);
}

#[tokio::test]
async fn fixed_discount_never_below_zero() {
    let e = env().await;
    mk(&e, promo("Potong 25rb", Auto, Fixed, 25_000)).await;
    assert_eq!(preview(&e, subtotal(100_000)).await.total, 75_000);
    let r = preview(&e, subtotal(10_000)).await;
    assert_eq!(r.discount_total, 10_000);
    assert_eq!(r.total, 0);
}

#[tokio::test]
async fn fixed_price_sets_unit_price() {
    let e = env().await;
    mk(&e, promo("Early bird", Auto, FixedPrice, 199_000)).await;
    let r = preview(&e, subtotal(499_000)).await;
    assert_eq!(r.total, 199_000);
    // qty applies per unit
    let r = preview(
        &e,
        QuoteInput {
            items: Some(vec![item("X", 499_000, 2)]),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(r.subtotal, 998_000);
    assert_eq!(r.total, 398_000);
    // a cheaper item is not raised
    let r = preview(&e, subtotal(100_000)).await;
    assert_eq!(r.total, 100_000);
    assert!(r.discounts.is_empty());
}

#[tokio::test]
async fn min_subtotal() {
    let e = env().await;
    let mut p = promo("Min", Code, Percent, 1000);
    p.min_subtotal = Some(200_000);
    mk_code(&e, p, "MIN200").await;
    let r = preview(&e, with_code(100_000, "min200")).await;
    assert_eq!(rejected(&r), vec![RejectReason::MinSubtotal]);
    assert_eq!(r.total, 100_000);
    let r = preview(&e, with_code(200_000, "MIN200")).await;
    assert_eq!(r.discount_total, 20_000);
    assert!(r.rejected.is_empty());
}

#[tokio::test]
async fn window_not_started_and_expired() {
    let e = env().await;
    let mut p = promo("Nanti", Code, Percent, 1000);
    p.starts_at = Some(in_secs(3600));
    mk_code(&e, p, "NANTI").await;
    let mut p = promo("Lewat", Code, Percent, 1000);
    p.ends_at = Some(in_secs(-10));
    mk_code(&e, p, "LEWAT").await;
    let r = preview(&e, with_code(100_000, "NANTI")).await;
    assert_eq!(rejected(&r), vec![RejectReason::NotStarted]);
    let r = preview(&e, with_code(100_000, "LEWAT")).await;
    assert_eq!(rejected(&r), vec![RejectReason::Expired]);

    // auto promos outside the window are skipped silently; the injected clock moves into it
    let mut p = promo("Auto nanti", Auto, Fixed, 5_000);
    p.starts_at = Some(in_secs(3600));
    p.ends_at = Some(in_secs(7200));
    mk(&e, p).await;
    let r = preview(&e, subtotal(100_000)).await;
    assert!(r.discounts.is_empty() && r.rejected.is_empty());
    let at = |dt: i64| {
        pricing::quote_at(
            &e.db,
            &e.cfg,
            &e.ctx,
            subtotal(100_000),
            QuoteMode::Preview,
            time::now() + dt,
        )
    };
    assert_eq!(at(4000).await.unwrap().discount_total, 5_000);
    assert_eq!(at(8000).await.unwrap().discount_total, 0);
}

#[tokio::test]
async fn product_scope_and_trusted_prices() {
    let e = env().await;
    tular_core::products::upsert(
        &e.db,
        &e.ctx,
        ProductInput {
            sku: "KELAS".into(),
            name: "Kelas AI".into(),
            price: 300_000,
            active: None,
        },
    )
    .await
    .unwrap();
    let mut p = promo("Khusus kelas", Code, Percent, 1000);
    p.product_skus = Some(vec!["KELAS".into()]);
    mk_code(&e, p, "KELAS10").await;

    // client unit_price is ignored for known products; only the scoped line is discounted
    let input = QuoteInput {
        items: Some(vec![item("KELAS", 1, 1), item("EBOOK", 100_000, 1)]),
        code: Some("KELAS10".into()),
        ..Default::default()
    };
    let r = preview(&e, input).await;
    assert_eq!(r.lines[0].unit_price, 300_000);
    assert_eq!(r.lines[0].name, "Kelas AI");
    assert_eq!(r.subtotal, 400_000);
    assert_eq!(r.discount_total, 30_000);

    let input = QuoteInput {
        items: Some(vec![item("EBOOK", 100_000, 1)]),
        code: Some("KELAS10".into()),
        ..Default::default()
    };
    let r = preview(&e, input).await;
    assert_eq!(rejected(&r), vec![RejectReason::ScopeMismatch]);
    assert_eq!(r.total, 100_000);

    // validation
    let bad = QuoteInput {
        items: Some(vec![tular_promo::QuoteItem {
            sku: Some("NOPE".into()),
            ..Default::default()
        }]),
        ..Default::default()
    };
    let err = pricing::quote(&e.db, &e.cfg, &e.ctx, bad, QuoteMode::Preview)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Validation { .. }));
    let err = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        QuoteInput::default(),
        QuoteMode::Preview,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Validation { .. }));
}

#[tokio::test]
async fn code_max_uses() {
    let e = env().await;
    let p = mk_code(&e, promo("Terbatas", Code, Fixed, 10_000), "SATU").await;
    let mut nc = new_codes(&p.id, Some("DUA"), None);
    nc.max_uses = Some(1);
    codes::create(&e.db, &e.cfg, &e.ctx, nc).await.unwrap();
    let mut input = with_code(100_000, "DUA");
    input.checkout_ref = Some("c1".into());
    let q = pricing::quote(&e.db, &e.cfg, &e.ctx, input, QuoteMode::Reserve)
        .await
        .unwrap();
    assert_eq!(q.discount_total, 10_000);
    let qid = q.quote_id.clone().unwrap();
    let mut conn = e.db.write.acquire().await.unwrap();
    let c = pricing::commit_quote(&mut conn, &e.site.id, &qid, time::now())
        .await
        .unwrap();
    assert_eq!(c.discount_total, 10_000);
    assert_eq!(c.promo_amounts, vec![(p.id.clone(), 10_000)]);
    // commit twice -> conflict
    let err = pricing::commit_quote(&mut conn, &e.site.id, &qid, time::now())
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Conflict(_)));
    drop(conn);
    let r = preview(&e, with_code(100_000, "DUA")).await;
    assert_eq!(rejected(&r), vec![RejectReason::MaxUses]);
    // the other code of the same promo is unaffected
    assert_eq!(
        preview(&e, with_code(100_000, "SATU")).await.discount_total,
        10_000
    );
}

#[tokio::test]
async fn code_states() {
    let e = env().await;
    let p = mk_code(&e, promo("Kode", Code, Fixed, 10_000), "AKTIF").await;
    let r = preview(&e, with_code(100_000, "TIDAKADA")).await;
    assert_eq!(rejected(&r), vec![RejectReason::NotFound]);
    let page = codes::list(&e.db, &e.ctx, Some(&p.id), Some(CodeKind::Promo), 10, None)
        .await
        .unwrap();
    assert_eq!(page.data.len(), 1);
    assert_eq!(page.data[0].code, "AKTIF");
    codes::set_status(&e.db, &e.ctx, &page.data[0].id, CodeStatus::Disabled)
        .await
        .unwrap();
    let r = preview(&e, with_code(100_000, "aktif")).await;
    assert_eq!(rejected(&r), vec![RejectReason::Inactive]);
    // paused promo behind a code
    codes::set_status(&e.db, &e.ctx, &page.data[0].id, CodeStatus::Active)
        .await
        .unwrap();
    promos::update(
        &e.db,
        &e.cfg,
        &e.ctx,
        &p.id,
        PromoPatch {
            status: Some(PromoStatus::Paused),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let r = preview(&e, with_code(100_000, "AKTIF")).await;
    assert_eq!(rejected(&r), vec![RejectReason::Inactive]);
}

#[tokio::test]
async fn per_customer_limit() {
    let e = env().await;
    let mut p = promo("Sekali", Code, Fixed, 10_000);
    p.per_customer_limit = Some(1);
    let p = mk_code(&e, p, "SEKALI").await;
    let now = time::now();
    sqlx::query(
        "INSERT INTO customers (id, site_id, email, created_at) VALUES ('cus_1', ?, 'budi@example.com', ?)",
    )
    .bind(&e.site.id)
    .bind(now)
    .execute(&e.db.write)
    .await
    .unwrap();
    let mut input = with_code(100_000, "SEKALI");
    input.customer = Some(tular_promo::CustomerInput {
        email: Some("Budi@Example.com".into()),
        ..Default::default()
    });
    assert_eq!(preview(&e, input.clone()).await.discount_total, 10_000);

    sqlx::query(
        "INSERT INTO conversions (id, site_id, order_id, customer_id, amount_paid, currency, source, occurred_at, created_at)
         VALUES ('cnv_1', ?, 'O1', 'cus_1', 90000, 'IDR', 'api', ?, ?)",
    )
    .bind(&e.site.id)
    .bind(now)
    .bind(now)
    .execute(&e.db.write)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversion_promos (conversion_id, promo_id, amount) VALUES ('cnv_1', ?, 10000)",
    )
    .bind(&p.id)
    .execute(&e.db.write)
    .await
    .unwrap();
    let r = preview(&e, input.clone()).await;
    assert_eq!(rejected(&r), vec![RejectReason::PerCustomerLimit]);
    // no customer given: not limited
    assert_eq!(
        preview(&e, with_code(100_000, "SEKALI"))
            .await
            .discount_total,
        10_000
    );

    // a refunded conversion no longer counts
    sqlx::query("UPDATE conversions SET status = 'refunded' WHERE id = 'cnv_1'")
        .execute(&e.db.write)
        .await
        .unwrap();
    assert_eq!(preview(&e, input).await.discount_total, 10_000);
}

#[tokio::test]
async fn stacking_table_all_stackable() {
    let e = env().await;
    mk(&e, promo("Early bird", Auto, FixedPrice, 199_000)).await;
    mk_code(&e, promo("Komunitas", Code, Percent, 1000), "KOMUNITAS10").await;
    let aff = referral_setup(&e, 500, true, Some("siti@example.com")).await;

    let r = preview(&e, subtotal(499_000)).await;
    assert_eq!(r.total, 199_000);

    let r = preview(&e, with_code(499_000, "KOMUNITAS10")).await;
    assert_eq!(r.total, 179_100);

    let mut input = with_code(499_000, "KOMUNITAS10");
    input.r#ref = Some(aff.to_lowercase());
    let r = preview(&e, input).await;
    assert_eq!(r.total, 170_145);
    assert_eq!(r.subtotal, 499_000);
    let amounts: Vec<i64> = r.discounts.iter().map(|d| d.amount).collect();
    assert_eq!(amounts, vec![300_000, 19_900, 8_955]);
    assert_eq!(r.discounts[2].source, DiscountSource::Referral);
    assert_eq!(r.affiliate_code.as_deref(), Some(aff.as_str()));
    assert!(r.rejected.is_empty());
}

#[tokio::test]
async fn stacking_non_stackable_code() {
    let e = env().await;
    mk(&e, promo("Early bird", Auto, FixedPrice, 199_000)).await;
    let mut p = promo("Komunitas", Code, Percent, 1000);
    p.stackable = Some(false);
    mk_code(&e, p, "KOMUNITAS10").await;
    let aff = referral_setup(&e, 500, true, None).await;

    // 10% non-stackable alone (449.100) loses to early bird + referral (189.050)
    let mut input = with_code(499_000, "KOMUNITAS10");
    input.r#ref = Some(aff.clone());
    let r = preview(&e, input).await;
    assert_eq!(r.total, 189_050);
    assert_eq!(r.discounts.len(), 2);
    assert_eq!(rejected(&r), vec![RejectReason::NotStackable]);
    assert_eq!(r.rejected[0].code, "KOMUNITAS10");

    // a bigger non-stackable code wins alone
    let mut p = promo("Besar", Code, Percent, 8000);
    p.stackable = Some(false);
    mk_code(&e, p, "BESAR80").await;
    let mut input = with_code(499_000, "BESAR80");
    input.r#ref = Some(aff);
    let r = preview(&e, input).await;
    assert_eq!(r.total, 99_800);
    assert_eq!(r.discounts.len(), 1);
    assert_eq!(r.discounts[0].code.as_deref(), Some("BESAR80"));
    // the auto promo and the ref referral lost silently
    assert!(r.rejected.is_empty());
}

#[tokio::test]
async fn referral_rules() {
    let e = env().await;
    let aff = referral_setup(&e, 500, true, Some("siti@example.com")).await;
    // via code field
    let r = preview(&e, with_code(100_000, &aff)).await;
    assert_eq!(r.total, 95_000);
    assert_eq!(r.discounts[0].source, DiscountSource::Referral);

    // self referral: rejected, no attribution, no discount
    let mut input = with_code(100_000, &aff);
    input.customer = Some(tular_promo::CustomerInput {
        email: Some("SITI@example.com".into()),
        ..Default::default()
    });
    let r = preview(&e, input).await;
    assert_eq!(rejected(&r), vec![RejectReason::SelfReferral]);
    assert!(r.affiliate_code.is_none());
    assert_eq!(r.total, 100_000);

    // paused program
    sqlx::query("UPDATE programs SET status = 'paused'")
        .execute(&e.db.write)
        .await
        .unwrap();
    let r = preview(&e, with_code(100_000, &aff)).await;
    assert_eq!(rejected(&r), vec![RejectReason::ProgramInactive]);
    sqlx::query("UPDATE programs SET status = 'active', buyer_discount_value = 0")
        .execute(&e.db.write)
        .await
        .unwrap();
    // zero buyer discount: still attributed
    let r = preview(&e, with_code(100_000, &aff)).await;
    assert_eq!(r.total, 100_000);
    assert_eq!(r.affiliate_code.as_deref(), Some(aff.as_str()));
    // blocked affiliate
    sqlx::query("UPDATE affiliates SET status = 'blocked'")
        .execute(&e.db.write)
        .await
        .unwrap();
    let r = preview(&e, with_code(100_000, &aff)).await;
    assert_eq!(rejected(&r), vec![RejectReason::Inactive]);
    assert!(r.affiliate_code.is_none());
}

fn reserve_input(n: &str) -> QuoteInput {
    let mut i = subtotal(100_000);
    i.checkout_ref = Some(n.into());
    i
}

#[tokio::test]
async fn reserve_slot_lifecycle() {
    let e = env().await;
    let mut p = promo("Satu slot", Auto, Fixed, 50_000);
    p.slots_total = Some(1);
    let p = mk(&e, p).await;
    let a = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("A"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap();
    assert_eq!(a.discount_total, 50_000);
    assert!(a.quote_id.is_some() && a.expires_at.is_some());
    assert_eq!(a.slots[0].slots_held, 1);
    assert_eq!(a.slots[0].remaining, Some(0));
    let b = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("B"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap();
    assert_eq!(b.discount_total, 0);

    // re-quote with the same ref does not consume a second slot and keeps the quote id
    let a2 = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("A"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap();
    assert_eq!(a2.discount_total, 50_000);
    assert_eq!(a2.quote_id, a.quote_id);
    let held: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM quote_promos")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(held, 1);
    assert_eq!(
        promos::slots(&e.db, &e.ctx, &p.id)
            .await
            .unwrap()
            .slots_held,
        1
    );

    // committed ref cannot be re-reserved
    let mut conn = e.db.write.acquire().await.unwrap();
    pricing::commit_quote(
        &mut conn,
        &e.site.id,
        a.quote_id.as_ref().unwrap(),
        time::now(),
    )
    .await
    .unwrap();
    drop(conn);
    let err = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("A"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Conflict(_)));
    let s = promos::slots(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!((s.slots_used, s.slots_held, s.remaining), (1, 0, Some(0)));
    assert_eq!(
        promos::get(&e.db, &e.ctx, &p.id)
            .await
            .unwrap()
            .slots_remaining,
        Some(0)
    );
}

#[tokio::test]
async fn hold_expiry_frees_the_slot() {
    let e = env().await;
    let mut p = promo("Satu", Auto, Fixed, 10_000);
    p.slots_total = Some(1);
    mk(&e, p).await;
    let t0 = time::now();
    let q = |r: &str| QuoteInput {
        subtotal: Some(100_000),
        checkout_ref: Some(r.into()),
        ..Default::default()
    };
    let a = pricing::quote_at(&e.db, &e.cfg, &e.ctx, q("A"), QuoteMode::Reserve, t0)
        .await
        .unwrap();
    assert_eq!(a.discount_total, 10_000);
    let b = pricing::quote_at(&e.db, &e.cfg, &e.ctx, q("B"), QuoteMode::Reserve, t0 + 60)
        .await
        .unwrap();
    assert_eq!(b.discount_total, 0);
    // past the 15 minute hold, even before the sweeper runs
    let c = pricing::quote_at(
        &e.db,
        &e.cfg,
        &e.ctx,
        q("C"),
        QuoteMode::Reserve,
        t0 + 16 * 60,
    )
    .await
    .unwrap();
    assert_eq!(c.discount_total, 10_000);
    // A and B are past their hold; C is still held
    assert_eq!(
        pricing::release_expired(&e.db, t0 + 16 * 60).await.unwrap(),
        2
    );
    assert_eq!(
        pricing::release_expired(&e.db, t0 + 16 * 60).await.unwrap(),
        0
    );
    // an expired quote is still honored on commit
    let mut conn = e.db.write.acquire().await.unwrap();
    let cm = pricing::commit_quote(
        &mut conn,
        &e.site.id,
        a.quote_id.as_ref().unwrap(),
        t0 + 17 * 60,
    )
    .await
    .unwrap();
    assert_eq!(cm.discount_total, 10_000);
}

#[tokio::test]
async fn pk_cannot_reserve() {
    let mut e = env().await;
    e.ctx.key_kind = Some(KeyKind::Pk);
    let err = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("x"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden));
    pricing::quote(&e.db, &e.cfg, &e.ctx, subtotal(1000), QuoteMode::Preview)
        .await
        .unwrap();
}

#[tokio::test]
async fn evaluate_for_conversion_consumes_and_warns() {
    let e = env().await;
    let mut p = promo("Komunitas", Code, Fixed, 20_000);
    p.slots_total = Some(1);
    let p = mk_code(&e, p, "KOM").await;
    let aff = referral_setup(&e, 500, true, None).await;
    let now = time::now();
    let mut conn = e.db.write.acquire().await.unwrap();
    let ev = pricing::evaluate_for_conversion(
        &mut conn,
        &e.ctx,
        Some("kom"),
        Some(&aff),
        None,
        100_000,
        now,
    )
    .await
    .unwrap();
    assert_eq!(ev.promo_amounts, vec![(p.id.clone(), 20_000)]);
    assert_eq!(ev.discount_total, 20_000 + 4_000);
    assert_eq!(ev.total, 76_000);
    assert!(ev.affiliate_id.is_some() && ev.code_id.is_some());
    assert!(ev.warnings.is_empty());
    // slots exhausted -> warning, no consumption
    let ev =
        pricing::evaluate_for_conversion(&mut conn, &e.ctx, Some("KOM"), None, None, 100_000, now)
            .await
            .unwrap();
    assert!(ev.promo_amounts.is_empty());
    assert_eq!(ev.warnings, vec!["promo_slots_full"]);
    let ev =
        pricing::evaluate_for_conversion(&mut conn, &e.ctx, Some("NOPE"), None, None, 100_000, now)
            .await
            .unwrap();
    assert_eq!(ev.warnings, vec!["code_not_found"]);
    drop(conn);
    let s = promos::slots(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!((s.slots_used, s.remaining), (1, Some(0)));
    let uses: i64 = sqlx::query_scalar("SELECT uses FROM codes WHERE code = 'KOM'")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(uses, 1);
}

#[tokio::test]
async fn refund_release_restores_slots() {
    let e = env().await;
    let mut p = promo("Satu", Code, Fixed, 20_000);
    p.slots_total = Some(1);
    let p = mk_code(&e, p, "KOM").await;
    let now = time::now();
    let mut conn = e.db.write.acquire().await.unwrap();
    let ev =
        pricing::evaluate_for_conversion(&mut conn, &e.ctx, Some("KOM"), None, None, 100_000, now)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO conversions (id, site_id, order_id, code_id, amount_paid, currency, source, occurred_at, created_at)
         VALUES ('cnv_1', ?, 'O1', ?, 80000, 'IDR', 'api', ?, ?)",
    )
    .bind(&e.site.id)
    .bind(&ev.code_id)
    .bind(now)
    .bind(now)
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversion_promos (conversion_id, promo_id, amount) VALUES ('cnv_1', ?, 20000)",
    )
    .bind(&p.id)
    .execute(&mut *conn)
    .await
    .unwrap();
    // stats see the completed conversion
    let st = promos::stats(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!(
        (st.uses, st.discount_total, st.revenue),
        (1, 20_000, 80_000)
    );
    pricing::refund_release(&mut conn, &e.site.id, "cnv_1")
        .await
        .unwrap();
    drop(conn);
    let s = promos::slots(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!((s.slots_used, s.remaining), (0, Some(1)));
    let uses: i64 = sqlx::query_scalar("SELECT uses FROM codes WHERE code = 'KOM'")
        .fetch_one(&e.db.read)
        .await
        .unwrap();
    assert_eq!(uses, 0);
}

#[tokio::test]
async fn tenant_isolation() {
    let e = env().await;
    let (_site_b, ctx_b) = other_site(&e.db).await;
    let p = mk_code(&e, promo("A only", Code, Fixed, 10_000), "ASAJA").await;
    mk(&e, promo("Auto A", Auto, Fixed, 5_000)).await;

    assert!(matches!(
        promos::get(&e.db, &ctx_b, &p.id).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        promos::slots(&e.db, &ctx_b, &p.id).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        promos::stats(&e.db, &ctx_b, &p.id).await,
        Err(Error::NotFound)
    ));
    let patch = PromoPatch {
        value: Some(1),
        ..Default::default()
    };
    assert!(matches!(
        promos::update(&e.db, &e.cfg, &ctx_b, &p.id, patch).await,
        Err(Error::NotFound)
    ));
    assert!(promos::list(&e.db, &ctx_b, None).await.unwrap().is_empty());
    assert!(matches!(
        codes::create(&e.db, &e.cfg, &ctx_b, new_codes(&p.id, Some("HACK"), None)).await,
        Err(Error::NotFound)
    ));
    let a_code = codes::list(&e.db, &e.ctx, Some(&p.id), None, 10, None)
        .await
        .unwrap()
        .data;
    assert!(matches!(
        codes::set_status(&e.db, &ctx_b, &a_code[0].id, CodeStatus::Disabled).await,
        Err(Error::NotFound)
    ));
    assert!(
        codes::list(&e.db, &ctx_b, None, None, 10, None)
            .await
            .unwrap()
            .data
            .is_empty()
    );

    // site B quoting with A's code sees nothing of A's promos
    let r = pricing::quote(
        &e.db,
        &e.cfg,
        &ctx_b,
        with_code(100_000, "ASAJA"),
        QuoteMode::Preview,
    )
    .await
    .unwrap();
    assert_eq!(rejected(&r), vec![RejectReason::NotFound]);
    assert_eq!(r.total, 100_000);
    // and A's quote ids are invisible to B
    let q = pricing::quote(
        &e.db,
        &e.cfg,
        &e.ctx,
        reserve_input("r"),
        QuoteMode::Reserve,
    )
    .await
    .unwrap();
    let mut conn = e.db.write.acquire().await.unwrap();
    assert!(matches!(
        pricing::commit_quote(
            &mut conn,
            &ctx_b.site.id,
            q.quote_id.as_ref().unwrap(),
            time::now()
        )
        .await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn promo_crud() {
    let e = env().await;
    assert!(matches!(
        promos::create(&e.db, &e.cfg, &e.ctx, promo("x", Auto, Percent, 10_001)).await,
        Err(Error::Validation { .. })
    ));
    let mut bad = promo("x", Auto, Fixed, 1);
    bad.code = Some("NOPE".into());
    assert!(matches!(
        promos::create(&e.db, &e.cfg, &e.ctx, bad).await,
        Err(Error::Validation { .. })
    ));
    let mut p = promo("Kode", Code, Percent, 1000);
    p.code = Some("halo10".into());
    p.slots_total = Some(5);
    let p = mk(&e, p).await;
    assert_eq!(p.codes, vec!["HALO10"]);
    assert_eq!(p.slots_remaining, Some(5));
    assert_eq!(p.status, PromoStatus::Active);
    // duplicate code is a conflict and leaves no half-created promo behind
    let mut dup = promo("Lain", Code, Percent, 1000);
    dup.code = Some("HALO10".into());
    assert!(matches!(
        promos::create(&e.db, &e.cfg, &e.ctx, dup).await,
        Err(Error::Conflict(_))
    ));
    assert_eq!(promos::list(&e.db, &e.ctx, None).await.unwrap().len(), 1);
    let u = promos::update(
        &e.db,
        &e.cfg,
        &e.ctx,
        &p.id,
        PromoPatch {
            slots_total: Some(None),
            name: Some("Baru".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(u.slots_total, None);
    assert_eq!(u.name, "Baru");
    let archived = promos::update(
        &e.db,
        &e.cfg,
        &e.ctx,
        &p.id,
        PromoPatch {
            status: Some(PromoStatus::Archived),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(archived.status, PromoStatus::Archived);
    assert_eq!(
        promos::list(&e.db, &e.ctx, Some(PromoStatus::Active))
            .await
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn free_plan_limits() {
    let (db, _d) = tular_core::testing::test_db().await;
    let cfg = tular_core::testing::test_config();
    let (_, _site, ctx) = tular_core::testing::seed(&db, Plan::Free).await;
    let mut ids = vec![];
    for i in 0..5 {
        ids.push(
            promos::create(&db, &cfg, &ctx, promo(&format!("p{i}"), Code, Fixed, 1))
                .await
                .unwrap()
                .id,
        );
    }
    assert!(matches!(
        promos::create(&db, &cfg, &ctx, promo("p6", Auto, Fixed, 1)).await,
        Err(Error::LimitExceeded { .. })
    ));
    // pausing frees a place, re-activating is limit-checked
    let status = |s| PromoPatch {
        status: Some(s),
        ..Default::default()
    };
    promos::update(&db, &cfg, &ctx, &ids[0], status(PromoStatus::Paused))
        .await
        .unwrap();
    promos::create(&db, &cfg, &ctx, promo("p6", Auto, Fixed, 1))
        .await
        .unwrap();
    assert!(matches!(
        promos::update(&db, &cfg, &ctx, &ids[0], status(PromoStatus::Active)).await,
        Err(Error::LimitExceeded { .. })
    ));
    // bulk codes need a paid plan
    assert!(matches!(
        codes::create(&db, &cfg, &ctx, new_codes(&ids[1], None, Some(5))).await,
        Err(Error::LimitExceeded { .. })
    ));
}

#[tokio::test]
async fn bulk_codes() {
    let e = env().await;
    let p = mk(&e, promo("Bulk", Code, Fixed, 1000)).await;
    let mut nc = new_codes(&p.id, None, Some(50));
    nc.prefix = Some("vip-".into());
    nc.max_uses = Some(1);
    let made = codes::create(&e.db, &e.cfg, &e.ctx, nc).await.unwrap();
    assert_eq!(made.len(), 50);
    let set: std::collections::HashSet<_> = made.iter().map(|c| c.code.clone()).collect();
    assert_eq!(set.len(), 50);
    assert!(
        made.iter()
            .all(|c| c.code.starts_with("VIP") && c.code.len() == 9 && c.max_uses == Some(1))
    );
    let p1 = codes::list(&e.db, &e.ctx, Some(&p.id), None, 20, None)
        .await
        .unwrap();
    assert_eq!(p1.data.len(), 20);
    let p2 = codes::list(
        &e.db,
        &e.ctx,
        Some(&p.id),
        None,
        40,
        p1.next_cursor.as_deref(),
    )
    .await
    .unwrap();
    assert_eq!(p2.data.len(), 30);
    assert!(p2.next_cursor.is_none());
    assert!(matches!(
        codes::create(&e.db, &e.cfg, &e.ctx, new_codes(&p.id, None, Some(1001))).await,
        Err(Error::Validation { .. })
    ));
    // an auto promo takes no codes
    let auto = mk(&e, promo("Auto", Auto, Fixed, 1)).await;
    assert!(matches!(
        codes::create(
            &e.db,
            &e.cfg,
            &e.ctx,
            new_codes(&auto.id, Some("ZZZ"), None)
        )
        .await,
        Err(Error::Validation { .. })
    ));
}
