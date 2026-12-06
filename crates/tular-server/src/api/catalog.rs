//! Products, promos and codes (secret endpoints).
use super::{
    common::{ApiJson, ApiPath, ApiQuery, ListQuery},
    errors::Errors,
    extract::SecretSite,
    public::IdPath,
    svc::{self, ProductPatch},
};
use crate::{app::AppState, error::AppResult};
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use tular_core::{Page, Product, products, products::ProductInput};
use tular_promo::{
    Code, CodeKind, CodeStatus, NewCodes, NewPromo, Promo, PromoPatch, PromoStats, PromoStatus,
    codes, promos,
};
use utoipa::{IntoParams, ToSchema};

// ------------------------------------------------------------------ products

#[utoipa::path(
    get, path = "/v1/products", tag = "products",
    summary = "List products (server-trusted prices for quotes)",
    params(ListQuery),
    responses((status = 200, body = Page<Product>), Errors),
    security(("bearer" = []))
)]
pub async fn list_products(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> AppResult<Json<Page<Product>>> {
    let all = products::list(&state.db, &ctx).await?;
    Ok(Json(svc::page_of_vec(all, q.limit, q.cursor.as_deref())))
}

#[utoipa::path(
    post, path = "/v1/products", tag = "products",
    summary = "Create or update a product by SKU",
    description = "Upsert keyed by `sku`. `price` is in minor units (IDR: rupiah).",
    request_body = ProductInput,
    responses((status = 200, body = Product), Errors),
    security(("bearer" = []))
)]
pub async fn upsert_product(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<ProductInput>,
) -> AppResult<Json<Product>> {
    Ok(Json(products::upsert(&state.db, &ctx, input).await?))
}

#[utoipa::path(
    patch, path = "/v1/products/{id}", tag = "products",
    summary = "Change name, price or active flag of a product",
    params(IdPath),
    request_body = ProductPatch,
    responses((status = 200, body = Product), Errors),
    security(("bearer" = []))
)]
pub async fn patch_product(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(patch): ApiJson<ProductPatch>,
) -> AppResult<Json<Product>> {
    Ok(Json(svc::product_patch(&state, &ctx, &p.id, patch).await?))
}

#[utoipa::path(
    delete, path = "/v1/products/{id}", tag = "products",
    summary = "Delete a product",
    params(IdPath),
    responses((status = 204, description = "Deleted"), Errors),
    security(("bearer" = []))
)]
pub async fn delete_product(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<StatusCode> {
    products::delete(&state.db, &ctx, &p.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ promos

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PromoListQuery {
    pub status: Option<PromoStatus>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/promos", tag = "promos",
    summary = "List promos",
    params(PromoListQuery),
    responses((status = 200, body = Page<Promo>), Errors),
    security(("bearer" = []))
)]
pub async fn list_promos(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<PromoListQuery>,
) -> AppResult<Json<Page<Promo>>> {
    Ok(Json(
        svc::promos_list(&state, &ctx, q.status, q.limit, q.cursor.as_deref()).await?,
    ))
}

#[utoipa::path(
    post, path = "/v1/promos", tag = "promos",
    summary = "Create a promo",
    description = "`percent` values are basis points (1000 = 10%). `fixed` is minor units off the order. `fixed_price` is the target unit price.",
    request_body = NewPromo,
    responses((status = 201, body = Promo), Errors),
    security(("bearer" = []))
)]
pub async fn create_promo(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<NewPromo>,
) -> AppResult<(StatusCode, Json<Promo>)> {
    let p = promos::create(&state.db, &state.cfg, &ctx, input).await?;
    Ok((StatusCode::CREATED, Json(p)))
}

#[utoipa::path(
    get, path = "/v1/promos/{id}", tag = "promos",
    summary = "Get a promo",
    params(IdPath),
    responses((status = 200, body = Promo), Errors),
    security(("bearer" = []))
)]
pub async fn get_promo(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<Promo>> {
    Ok(Json(promos::get(&state.db, &ctx, &p.id).await?))
}

#[utoipa::path(
    patch, path = "/v1/promos/{id}", tag = "promos",
    summary = "Update a promo (including pause, resume, archive)",
    params(IdPath),
    request_body = PromoPatch,
    responses((status = 200, body = Promo), Errors),
    security(("bearer" = []))
)]
pub async fn update_promo(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(patch): ApiJson<PromoPatch>,
) -> AppResult<Json<Promo>> {
    Ok(Json(
        promos::update(&state.db, &state.cfg, &ctx, &p.id, patch).await?,
    ))
}

#[utoipa::path(
    get, path = "/v1/promos/{id}/stats", tag = "promos",
    summary = "Uses, discount given, revenue and slots of a promo",
    params(IdPath),
    responses((status = 200, body = PromoStats), Errors),
    security(("bearer" = []))
)]
pub async fn promo_stats(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<Json<PromoStats>> {
    Ok(Json(promos::stats(&state.db, &ctx, &p.id).await?))
}

// ------------------------------------------------------------------ codes

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CodeListQuery {
    pub promo_id: Option<String>,
    pub kind: Option<CodeKind>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[utoipa::path(
    get, path = "/v1/codes", tag = "codes",
    summary = "List codes (promo codes and affiliate codes)",
    params(CodeListQuery),
    responses((status = 200, body = Page<Code>), Errors),
    security(("bearer" = []))
)]
pub async fn list_codes(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiQuery(q): ApiQuery<CodeListQuery>,
) -> AppResult<Json<Page<Code>>> {
    let limit = tular_core::page::clamp_limit(q.limit);
    Ok(Json(
        codes::list(
            &state.db,
            &ctx,
            q.promo_id.as_deref(),
            q.kind,
            limit,
            q.cursor.as_deref(),
        )
        .await?,
    ))
}

#[utoipa::path(
    post, path = "/v1/codes", tag = "codes",
    summary = "Create one code or a bulk batch for a promo",
    description = "Single: pass `code`. Bulk: pass `count` (1 to 1000, paid plans) and an optional `prefix`.",
    request_body = NewCodes,
    responses((status = 201, body = Page<Code>), Errors),
    security(("bearer" = []))
)]
pub async fn create_codes(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiJson(input): ApiJson<NewCodes>,
) -> AppResult<(StatusCode, Json<Page<Code>>)> {
    let made = codes::create(&state.db, &state.cfg, &ctx, input).await?;
    Ok((StatusCode::CREATED, Json(Page::new(made, None))))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CodePatch {
    pub status: CodeStatus,
}

#[utoipa::path(
    patch, path = "/v1/codes/{id}", tag = "codes",
    summary = "Enable or disable a code",
    params(IdPath),
    request_body = CodePatch,
    responses((status = 200, body = Code), Errors),
    security(("bearer" = []))
)]
pub async fn patch_code(
    State(state): State<AppState>,
    SecretSite(ctx): SecretSite,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(body): ApiJson<CodePatch>,
) -> AppResult<Json<Code>> {
    Ok(Json(
        codes::set_status(&state.db, &ctx, &p.id, body.status).await?,
    ))
}
