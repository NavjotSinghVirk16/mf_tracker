use crate::nav_sync::services::coordinator::{BackfillRequest, BackfillSummary};
use crate::state::{AdminUser, AppState, ErrorResponse};
use axum::{Json, extract::State, http::StatusCode};

pub async fn trigger_backfill(
    State(state): State<AppState>,
    _admin: AdminUser,
    payload: Option<Json<BackfillRequest>>,
) -> Result<Json<BackfillSummary>, (StatusCode, Json<ErrorResponse>)> {
    let req = payload.map(|Json(r)| r).unwrap_or_default();
    let summary = state.sync_coordinator.run_manual_backfill(req).await.map_err(|err| {
        let st = if err.contains("already running") { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST };
        (st, Json(ErrorResponse { error: err }))
    })?;
    Ok(Json(summary))
}
