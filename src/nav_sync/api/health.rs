use crate::nav_sync::{repository::nav_repo::{self, SyncHealthReport}, services::coordinator::SyncCoordinator};
use crate::state::{AdminUser, AppState, ErrorResponse, PortfolioViewer};
use axum::{Json, extract::State, http::StatusCode};

pub async fn get_sync_health(State(state): State<AppState>, viewer: PortfolioViewer) -> Result<Json<SyncHealthReport>, (StatusCode, Json<ErrorResponse>)> {
    let (state_clone, port_db, today_ist) = (state.clone(), viewer.portfolio_db.clone(), SyncCoordinator::today_ist());
    let eps = crate::portfolio::config::PortfolioConfig::load().active_units_epsilon;
    let report = tokio::task::spawn_blocking(move || -> Result<SyncHealthReport, String> {
        let pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nconn = state_clone.open_readonly_nav()?;
        let mut stmt = pconn.prepare("SELECT isin, MAX(scheme_code), MAX(fund_name) FROM transactions GROUP BY isin HAVING ROUND(SUM(units), 4) > ?1").map_err(|e| e.to_string())?;
        let held: Vec<(String, Option<i64>, String)> = stmt.query_map([eps], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        nav_repo::get_sync_health_report(&nconn, today_ist, &held).map_err(|e| e.to_string())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Health worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(report))
}
pub async fn refresh_lifecycle_handler(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (nav_db, today_ist) = (state.nav_db.clone(), SyncCoordinator::today_ist());
    let st = tokio::task::spawn_blocking(move || -> Result<nav_repo::LifecycleTransitionStats, String> {
        let mut n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
        nav_repo::refresh_scheme_lifecycle_statuses(&mut n, today_ist).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({
        "reactivated_count": st.reactivated_count,
        "closed_count": st.closed_count,
        "message": format!("100-day lifecycle refresh complete: {} reactivated, {} closed.", st.reactivated_count, st.closed_count)
    })))
}
