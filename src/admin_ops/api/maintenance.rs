use crate::auth::{AdminUser, ErrorResponse};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use tracing::info;

#[derive(Deserialize)]
pub struct MaintenanceActionRequest { pub action: String }

#[derive(Serialize)]
pub struct MaintenanceActionResponse { pub action: String, pub message: String }

pub async fn run_maintenance_action(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<MaintenanceActionRequest>,
) -> Result<Json<MaintenanceActionResponse>, (StatusCode, Json<ErrorResponse>)> {
    let action = payload.action.trim().to_lowercase();
    info!(admin_user = %admin.auth.user_id, %action, "Executing admin maintenance action");
    if action == "relink_schemes" {
        let port = std::env::var("PORT").unwrap_or_else(|_| "8077".to_string());
        let url = format!("http://127.0.0.1:{}/api/portfolio/relink-schemes", port.trim());
        let res = reqwest::Client::new().post(&url).bearer_auth(&admin.auth.token).send().await
            .map_err(|e| (StatusCode::BAD_GATEWAY, Json(ErrorResponse { error: e.to_string() })))?;
        let val: serde_json::Value = res.json().await.unwrap_or_default();
        let message = val["message"].as_str().unwrap_or("Relink completed").to_string();
        return Ok(Json(MaintenanceActionResponse { action: payload.action, message }));
    }
    let (nav_db, auth_db) = (state.nav_db.clone(), state.auth_db.clone());
    let msg = tokio::task::spawn_blocking(move || -> Result<String, String> {
        match action.as_str() {
            "refresh_lifecycle" => {
                let mut n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
                let st = crate::nav_sync::repository::nav_repo::refresh_scheme_lifecycle_statuses(&mut n, chrono::Utc::now().date_naive()).map_err(|e| e.to_string())?;
                Ok(format!("100-day lifecycle refresh complete: {} reactivated, {} closed.", st.reactivated_count, st.closed_count))
            }
            "wal_checkpoint" => {
                nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;").map_err(|e| e.to_string())?;
                auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;").map_err(|e| e.to_string())?;
                Ok("WAL checkpoint & query planner optimization completed cleanly.".into())
            }
            _ => Err("Unknown maintenance action".into()),
        }
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Maintenance worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(MaintenanceActionResponse { action: payload.action, message: msg }))
}
