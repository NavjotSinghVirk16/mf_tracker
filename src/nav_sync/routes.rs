use super::api::{backfill::*, events::*, health::*};
use crate::state::AppState;
use axum::{Router, routing::{get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/events", get(stream_nav_events))
        .route("/api/health/sync", get(get_sync_health))
        .route("/api/sync/backfill", post(trigger_backfill))
        .route("/api/sync/refresh-lifecycle", post(refresh_lifecycle_handler))
}
