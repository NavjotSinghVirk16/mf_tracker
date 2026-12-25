use super::{sharing, users};
use crate::state::AppState;
use axum::Router;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(users::api::routes::router())
        .merge(sharing::api::routes::router())
}
