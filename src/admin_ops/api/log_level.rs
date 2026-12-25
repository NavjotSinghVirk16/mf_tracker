use crate::auth::{AdminUser, ErrorResponse};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use tracing::info;

#[derive(Deserialize, Serialize)]
pub struct LogLevelPayload { pub filter: String }

pub async fn get_log_level(State(state): State<AppState>, _admin: AdminUser) -> Json<LogLevelPayload> {
    let fallback = crate::admin_ops::config::AdminOpsConfig::load().default_log_filter;
    let filter = state.active_log_filter.read().map(|g| g.clone()).unwrap_or(fallback);
    Json(LogLevelPayload { filter })
}

pub async fn set_log_level(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<LogLevelPayload>,
) -> Result<Json<LogLevelPayload>, (StatusCode, Json<ErrorResponse>)> {
    info!(admin_user = %admin.auth.user_id, new_filter = %payload.filter, "Admin changing runtime log level");
    let applied = state.set_log_filter(&payload.filter).map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(LogLevelPayload { filter: applied }))
}
