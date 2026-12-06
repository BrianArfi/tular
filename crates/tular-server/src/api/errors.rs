//! Error envelope documented in OpenAPI.
use serde::Serialize;
use utoipa::{IntoResponses, ToSchema};

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorDetail {
    /// Stable snake_case code, for example `not_found` or `reserve_requires_secret_key`.
    pub code: String,
    pub message: String,
    /// The offending field for validation errors.
    pub field: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

/// Error responses shared by every endpoint.
#[derive(IntoResponses)]
#[allow(dead_code)]
pub enum Errors {
    /// Validation error. `error.code` says which rule failed.
    #[response(status = 400)]
    BadRequest(ErrorBody),
    /// Missing, invalid or revoked key.
    #[response(status = 401)]
    Unauthorized(ErrorBody),
    /// The key kind cannot do this (for example a pk key on a secret endpoint).
    #[response(status = 403)]
    Forbidden(ErrorBody),
    /// Unknown id, or it belongs to another site.
    #[response(status = 404)]
    NotFound(ErrorBody),
    /// The request clashes with existing data (duplicate, already committed).
    #[response(status = 409)]
    Conflict(ErrorBody),
    /// A plan limit is reached (`limit_exceeded`).
    #[response(status = 402)]
    LimitExceeded(ErrorBody),
    /// Too many requests, retry after the `Retry-After` header.
    #[response(status = 429)]
    RateLimited(ErrorBody),
}
