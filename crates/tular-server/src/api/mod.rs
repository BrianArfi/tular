use crate::app::AppState;
use axum::Router;

pub mod extract;

pub fn routes() -> Router<AppState> {
    Router::new()
}
