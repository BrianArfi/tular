//! Account level endpoints: `/v1/me`, sites and keys.
use super::{
    common::{ApiJson, ApiPath, ApiQuery, ListQuery, SecretKey},
    errors::Errors,
    extract::AccountKey,
    public::IdPath,
    svc::{self, CreatedKey, Me, NewKey},
};
use crate::{app::AppState, error::AppResult};
use axum::{Json, extract::State, http::StatusCode};
use tular_core::sites::{NewSite, SitePatch};
use tular_core::{ApiKeyInfo, Page, Site, auth, sites};

#[utoipa::path(
    get, path = "/v1/me", tag = "account",
    summary = "Account, effective plan, limits, usage and sites",
    responses((status = 200, body = Me), Errors),
    security(("bearer" = []))
)]
pub async fn me(State(state): State<AppState>, key: SecretKey) -> AppResult<Json<Me>> {
    Ok(Json(svc::me(&state, &key.account, &key.key).await?))
}

#[utoipa::path(
    get, path = "/v1/sites", tag = "account",
    summary = "List the account's sites",
    params(ListQuery),
    responses((status = 200, body = Page<Site>), Errors),
    security(("bearer" = []))
)]
pub async fn list_sites(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> AppResult<Json<Page<Site>>> {
    let all = sites::list(&state.db, &actx.account.id).await?;
    Ok(Json(svc::page_of_vec(all, q.limit, q.cursor.as_deref())))
}

#[utoipa::path(
    post, path = "/v1/sites", tag = "account",
    summary = "Create a site",
    request_body = NewSite,
    responses((status = 201, body = Site), Errors),
    security(("bearer" = []))
)]
pub async fn create_site(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiJson(input): ApiJson<NewSite>,
) -> AppResult<(StatusCode, Json<Site>)> {
    let site = sites::create(&state.db, &state.cfg, &actx.account, input).await?;
    Ok((StatusCode::CREATED, Json(site)))
}

#[utoipa::path(
    patch, path = "/v1/sites/{id}", tag = "account",
    summary = "Update a site (name, url, allowed origins, branding, timezone, locale)",
    params(IdPath),
    request_body = SitePatch,
    responses((status = 200, body = Site), Errors),
    security(("bearer" = []))
)]
pub async fn update_site(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(patch): ApiJson<SitePatch>,
) -> AppResult<Json<Site>> {
    let ctx = svc::site_for_account(&state, &actx, &p.id).await?;
    Ok(Json(
        sites::update(&state.db, &state.cfg, &ctx, patch).await?,
    ))
}

#[utoipa::path(
    get, path = "/v1/sites/{id}/keys", tag = "account",
    summary = "List active keys of a site (never the raw key)",
    params(IdPath),
    responses((status = 200, body = Page<ApiKeyInfo>), Errors),
    security(("bearer" = []))
)]
pub async fn list_keys(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiPath(p): ApiPath<IdPath>,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> AppResult<Json<Page<ApiKeyInfo>>> {
    let site = sites::resolve(&state.db, &actx.account, &p.id).await?;
    let keys = auth::list_keys(&state.db, &actx.account.id, Some(&site.id)).await?;
    Ok(Json(svc::page_of_vec(keys, q.limit, q.cursor.as_deref())))
}

#[utoipa::path(
    post, path = "/v1/sites/{id}/keys", tag = "account",
    summary = "Create a pk or sk key for a site",
    description = "The raw key is in the response once and cannot be read again.",
    params(IdPath),
    request_body = NewKey,
    responses((status = 201, body = CreatedKey), Errors),
    security(("bearer" = []))
)]
pub async fn create_key(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiPath(p): ApiPath<IdPath>,
    ApiJson(input): ApiJson<NewKey>,
) -> AppResult<(StatusCode, Json<CreatedKey>)> {
    let created = svc::key_create(&state, &actx, &p.id, input).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

#[utoipa::path(
    delete, path = "/v1/keys/{id}", tag = "account",
    summary = "Revoke a key",
    params(IdPath),
    responses((status = 204, description = "Revoked"), Errors),
    security(("bearer" = []))
)]
pub async fn revoke_key(
    State(state): State<AppState>,
    AccountKey(actx): AccountKey,
    ApiPath(p): ApiPath<IdPath>,
) -> AppResult<StatusCode> {
    auth::revoke_key(&state.db, &actx.account.id, &p.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
