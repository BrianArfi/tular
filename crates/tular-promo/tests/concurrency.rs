mod common;
use common::*;
use tular_core::time;
use tular_promo::{DiscountType::*, PromoKind::*, QuoteInput, QuoteMode, pricing, promos};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hundred_tasks_ten_slots_exactly_ten() {
    let e = env().await;
    let mut p = promo("Early bird", Auto, Fixed, 50_000);
    p.slots_total = Some(10);
    let p = mk(&e, p).await;

    let mut set = tokio::task::JoinSet::new();
    for i in 0..100 {
        let db = e.db.clone();
        let cfg = e.cfg.clone();
        let ctx = e.ctx.clone();
        set.spawn(async move {
            let input = QuoteInput {
                subtotal: Some(499_000),
                checkout_ref: Some(format!("order-{i}")),
                customer: Some(tular_promo::CustomerInput {
                    email: Some(format!("buyer{i}@example.com")),
                    ..Default::default()
                }),
                ..Default::default()
            };
            pricing::quote(&db, &cfg, &ctx, input, QuoteMode::Reserve).await
        });
    }
    let mut winners = Vec::new();
    while let Some(r) = set.join_next().await {
        let q = r.unwrap().unwrap();
        if q.discounts
            .iter()
            .any(|d| d.promo_id.as_deref() == Some(p.id.as_str()))
        {
            winners.push(q.quote_id.unwrap());
        }
    }
    assert_eq!(winners.len(), 10, "exactly 10 reservations get the promo");

    let s = promos::slots(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!((s.slots_used, s.slots_held, s.remaining), (0, 10, Some(0)));

    for id in &winners {
        let mut conn = e.db.write.acquire().await.unwrap();
        pricing::commit_quote(&mut conn, &e.site.id, id, time::now())
            .await
            .unwrap();
    }
    let s = promos::slots(&e.db, &e.ctx, &p.id).await.unwrap();
    assert_eq!((s.slots_used, s.slots_held, s.remaining), (10, 0, Some(0)));
}
