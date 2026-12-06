use crate::error::AppResult;
use askama::Template;
use axum::response::Html;

pub mod admin;
pub mod auth;
pub mod demo;
pub mod labels;
pub mod panel;
pub mod portal;
pub mod public;
pub mod redirect;

/// Render an askama template to an HTML response.
pub fn render<T: Template>(t: T) -> AppResult<Html<String>> {
    Ok(Html(t.render()?))
}
