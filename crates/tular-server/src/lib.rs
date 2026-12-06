//! Tular server: axum app, REST API, MCP, web UI.
pub mod api;
pub mod app;
pub mod assets;
pub mod blog;
pub mod error;
pub mod mcp;
pub mod openapi;
pub mod ratelimit;
pub mod router;
pub mod security;
pub mod web;

pub use app::AppState;
pub use error::{AppError, AppResult};
