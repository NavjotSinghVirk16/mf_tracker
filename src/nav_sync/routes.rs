use super::api::{backfill::*, events::*, health::*};
use crate::state::AppState;
use axum::{Router, routing::{get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/events", get(stream_nav_events))
        .route("/api/health/sync", get(get_sync_health))
        .route("/api/sync/backfill", post(trigger_backfill))
        .route("/api/sync/refresh-lifecycle", post(refresh_lifecycle_handler))
        .route("/api/admin/isin-links/pending", get(get_pending_isin_links_handler))
        .route("/api/admin/isin-links/ai-hints", post(generate_isin_ai_hints_handler))
        .route("/api/admin/isin-links/import-hints", post(import_isin_ai_hints_handler))
        .route("/api/admin/isin-links/approve-high-confidence", post(approve_high_confidence_isin_links_handler))
        .route("/api/admin/isin-links/{isin}/resolve", post(resolve_isin_link_handler))
}
