#![allow(dead_code)]
use tular_core::{
    Config, Db, Plan, Site, SiteCtx,
    testing::{seed, test_config, test_db},
    time,
};
use tular_promo::{
    DiscountType, NewCodes, NewPromo, Promo, PromoKind, QuoteInput, QuoteItem, codes, promos,
};

pub struct Env {
    pub db: Db,
    pub _dir: tempfile::TempDir,
    pub cfg: Config,
    pub site: Site,
    pub ctx: SiteCtx,
}

pub async fn env() -> Env {
    let (db, dir) = test_db().await;
    let (_, site, ctx) = seed(&db, Plan::Pro).await;
    Env {
        db,
        _dir: dir,
        cfg: test_config(),
        site,
        ctx,
    }
}

/// Second site in the same database (other account).
pub async fn other_site(db: &Db) -> (Site, SiteCtx) {
    let (_, site, ctx) = seed(db, Plan::Pro).await;
    (site, ctx)
}

pub fn promo(name: &str, kind: PromoKind, ty: DiscountType, value: i64) -> NewPromo {
    NewPromo {
        name: name.into(),
        kind,
        discount_type: ty,
        value,
        max_discount: None,
        min_subtotal: None,
        starts_at: None,
        ends_at: None,
        slots_total: None,
        per_customer_limit: None,
        product_skus: None,
        stackable: None,
        priority: None,
        code: None,
    }
}

pub async fn mk(e: &Env, p: NewPromo) -> Promo {
    promos::create(&e.db, &e.cfg, &e.ctx, p).await.unwrap()
}

/// Code promo with one code attached.
pub async fn mk_code(e: &Env, mut p: NewPromo, code: &str) -> Promo {
    p.kind = PromoKind::Code;
    p.code = Some(code.into());
    mk(e, p).await
}

pub fn subtotal(n: i64) -> QuoteInput {
    QuoteInput {
        subtotal: Some(n),
        ..Default::default()
    }
}

pub fn with_code(n: i64, code: &str) -> QuoteInput {
    QuoteInput {
        subtotal: Some(n),
        code: Some(code.into()),
        ..Default::default()
    }
}

pub fn item(sku: &str, unit: i64, qty: i64) -> QuoteItem {
    QuoteItem {
        sku: Some(sku.into()),
        name: None,
        unit_price: Some(unit),
        qty: Some(qty),
    }
}

pub fn in_secs(secs: i64) -> String {
    time::to_rfc3339(time::now() + secs)
}

/// Program + affiliate with an affiliate code; returns the code text.
pub async fn referral_setup(
    e: &Env,
    buyer_bp: i64,
    stackable: bool,
    aff_email: Option<&str>,
) -> String {
    let now = time::now();
    sqlx::query(
        "INSERT INTO programs (id, site_id, buyer_discount_type, buyer_discount_value,
           buyer_discount_stackable, created_at, updated_at)
         VALUES ('prg_1', ?, 'percent', ?, ?, ?, ?)",
    )
    .bind(&e.site.id)
    .bind(buyer_bp)
    .bind(stackable)
    .bind(now)
    .bind(now)
    .execute(&e.db.write)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO affiliates (id, site_id, name, email, portal_token_hash, share_token, created_at)
         VALUES ('aff_1', ?, 'Siti', ?, 'ph', 'st', ?)",
    )
    .bind(&e.site.id)
    .bind(aff_email)
    .bind(now)
    .execute(&e.db.write)
    .await
    .unwrap();
    let mut conn = e.db.write.acquire().await.unwrap();
    codes::create_affiliate_code(&mut conn, &e.site.id, "aff_1", "Siti")
        .await
        .unwrap()
        .code
}

pub async fn add_codes(e: &Env, promo_id: &str, code: &str, max_uses: Option<i64>) {
    codes::create(
        &e.db,
        &e.cfg,
        &e.ctx,
        NewCodes {
            promo_id: promo_id.into(),
            code: Some(code.into()),
            count: None,
            prefix: None,
            max_uses,
        },
    )
    .await
    .unwrap();
}
