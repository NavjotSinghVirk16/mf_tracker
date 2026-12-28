use crate::state::{AdminUser, AppState, ErrorResponse};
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
        let prov = state.portfolio_maint_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioMaintenanceProvider missing".into() })))?;
        let (st_c, port_db) = (state.clone(), admin.auth.portfolio_db.clone());
        let updated = tokio::task::spawn_blocking(move || prov.relink_schemes(&st_c, &port_db)).await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
            .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
        let message = format!("Scheme code & category relink complete: updated {updated} transaction rows.");
        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "maintenance", "message": message }).to_string());
        return Ok(Json(MaintenanceActionResponse { action: payload.action, message }));
    }
    if action == "refresh_lifecycle" {
        let st = state.sync_coordinator.refresh_lifecycle().await
            .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
        let message = format!("100-day lifecycle refresh complete: {} reactivated, {} closed.", st.reactivated_count, st.closed_count);
        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "maintenance", "message": message }).to_string());
        return Ok(Json(MaintenanceActionResponse { action: payload.action, message }));
    }
    let (nav_db, auth_db) = (state.nav_db.clone(), state.auth_db.clone());
    let msg = tokio::task::spawn_blocking(move || -> Result<String, String> {
        match action.as_str() {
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
