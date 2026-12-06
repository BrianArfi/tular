#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("not found")]
    NotFound,
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("{message}")]
    Validation {
        field: Option<String>,
        code: String,
        message: String,
    },
    #[error("{0}")]
    Conflict(String),
    #[error("limit exceeded: {what} (max {limit})")]
    LimitExceeded { what: String, limit: i64 },
    #[error("rate limited")]
    RateLimited,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Build a validation error for one field.
pub fn invalid(field: &str, code: &str, msg: &str) -> Error {
    Error::Validation {
        field: if field.is_empty() {
            None
        } else {
            Some(field.to_string())
        },
        code: code.to_string(),
        message: msg.to_string(),
    }
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::RowNotFound => Error::NotFound,
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                Error::Conflict("resource already exists".to_string())
            }
            _ => Error::Internal(anyhow::Error::new(e)),
        }
    }
}

impl From<sqlx::migrate::MigrateError> for Error {
    fn from(e: sqlx::migrate::MigrateError) -> Self {
        Error::Internal(anyhow::Error::new(e))
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Internal(anyhow::Error::new(e))
    }
}
