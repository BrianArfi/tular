#![allow(dead_code)]
use tular_core::{
    Config, Db, Plan, Secrets, SiteCtx,
    testing::{seed, test_config, test_db},
};
use tular_promo::CustomerInput;
use tular_referral::*;

pub struct Env {
    pub db: Db,
    pub _dir: tempfile::TempDir,
    pub cfg: Config,
    pub secrets: Secrets,
    pub ctx: SiteCtx,
}

pub async fn env(plan: Plan) -> Env {
    let (db, dir) = test_db().await;
    let cfg = test_config();
    let secrets = cfg.secrets().unwrap();
    let (_, _, ctx) = seed(&db, plan).await;
    Env {
        db,
        _dir: dir,
        cfg,
        secrets,
        ctx,
    }
}

/// Another site (other account) in the same database.
pub async fn other_site(e: &Env, plan: Plan) -> SiteCtx {
    let (_, _, ctx) = seed(&e.db, plan).await;
    ctx
}

pub async fn default_program(e: &Env) -> Program {
    program::upsert(&e.db, &e.ctx, ProgramInput::default())
        .await
        .unwrap()
}

pub fn conv(order_id: &str, amount: i64, email: &str, code: Option<&str>) -> ConversionInput {
    ConversionInput {
        order_id: order_id.into(),
        quote_id: None,
        amount_paid: amount,
        currency: None,
        customer: Some(CustomerInput {
            email: Some(email.into()),
            phone: None,
            name: Some(email.split('@').next().unwrap().to_string()),
        }),
        code: code.map(str::to_string),
        r#ref: None,
        product_name: Some("Kelas Contoh".into()),
        subtotal: None,
        occurred_at: None,
        metadata: None,
    }
}

pub async fn record(e: &Env, input: ConversionInput) -> ConversionResult {
    conversions::record(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        input,
        ConversionSource::Api,
    )
    .await
    .unwrap()
}

pub async fn new_aff(
    e: &Env,
    name: &str,
    email: &str,
    parent_code: Option<&str>,
) -> CreatedAffiliate {
    affiliates::create(
        &e.db,
        &e.cfg,
        &e.secrets,
        &e.ctx,
        NewAffiliate {
            name: name.into(),
            email: Some(email.into()),
            phone: None,
            parent_code: parent_code.map(str::to_string),
            code: None,
            status: None,
        },
        AffiliateSource::Manual,
    )
    .await
    .unwrap()
}

pub async fn comms_of(e: &Env, affiliate_id: &str) -> Vec<Commission> {
    commissions::list(
        &e.db,
        &e.ctx,
        CommissionFilter {
            affiliate_id: Some(affiliate_id.into()),
            ..Default::default()
        },
        200,
        None,
    )
    .await
    .unwrap()
    .data
}

pub fn details() -> PayoutDetails {
    PayoutDetails {
        method: "bank".into(),
        provider: "BCA".into(),
        account_number: "1234567890".into(),
        account_name: "Andi Pratama".into(),
    }
}

pub const DAY: i64 = 86_400;
