use super::shares::*;
use crate::state::AppState;
use axum::{Router, routing::{delete, get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/auth/shares", get(get_portfolio_shares).post(add_portfolio_share))
        .route("/api/auth/shares/{viewer_id}", delete(remove_portfolio_share))
        .route("/api/auth/users/search", get(search_share_users))
        .route("/api/auth/share-requests", post(create_share_request_handler))
        .route("/api/auth/share-requests/{requester_id}/approve", post(approve_share_request_handler))
        .route("/api/auth/share-requests/{user_id}", delete(decline_share_request_handler))
}
