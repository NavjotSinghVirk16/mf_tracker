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
    let (nav_db, auth_db, port_db) = (state.nav_db.clone(), state.auth_db.clone(), admin.auth.portfolio_db.clone());
    let today_ist = crate::nav_sync::SyncCoordinator::today_ist();
    let msg = tokio::task::spawn_blocking(move || -> Result<String, String> {
        match action.as_str() {
            "relink_schemes" => {
                let mut p = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
                let n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
                let u = crate::repository::portfolio_repo::backfill_missing_scheme_codes(&mut p, &n)?;
                Ok(format!("Scheme code & category relink complete: updated {u} transaction rows."))
            }
            "refresh_lifecycle" => {
                let mut n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
                let st = crate::nav_sync::repository::nav_repo::refresh_scheme_lifecycle_statuses(&mut n, today_ist).map_err(|e| e.to_string())?;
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
