use crate::auth::{AdminUser, ErrorResponse};
use crate::nav_sync::services::coordinator::{BackfillRequest, BackfillSummary};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};

pub async fn trigger_backfill(
    State(state): State<AppState>,
    admin: AdminUser,
    payload: Option<Json<BackfillRequest>>,
) -> Result<Json<BackfillSummary>, (StatusCode, Json<ErrorResponse>)> {
    let req = payload.map(|Json(r)| r).unwrap_or_default();
    let summary = state.sync_coordinator.run_manual_backfill(req).await.map_err(|err| {
        let st = if err.contains("already running") { StatusCode::CONFLICT } else { StatusCode::BAD_REQUEST };
        (st, Json(ErrorResponse { error: err }))
    })?;
    let url = crate::config::AppConfig::loopback_url("/api/portfolio/relink-schemes");
    let _ = reqwest::Client::new().post(&url).bearer_auth(&admin.auth.token).send().await;
    Ok(Json(summary))
}
