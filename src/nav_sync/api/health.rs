use crate::auth::{ErrorResponse, PortfolioViewer};
use crate::nav_sync::{repository::nav_repo::{self, SyncHealthReport}, services::coordinator::SyncCoordinator};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};

pub async fn get_sync_health(State(state): State<AppState>, viewer: PortfolioViewer) -> Result<Json<SyncHealthReport>, (StatusCode, Json<ErrorResponse>)> {
    let (state_clone, port_db, is_ro, today_ist) = (state.clone(), viewer.portfolio_db.clone(), viewer.is_read_only, SyncCoordinator::today_ist());
    let report = tokio::task::spawn_blocking(move || -> Result<SyncHealthReport, String> {
        let mut pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nconn = state_clone.open_readonly_nav()?;
        if !is_ro { let _ = crate::repository::portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn); }
        let mut stmt = pconn.prepare("SELECT isin, MAX(scheme_code), MAX(fund_name) FROM transactions GROUP BY isin HAVING ROUND(SUM(units), 4) > 0.0001").map_err(|e| e.to_string())?;
        let held: Vec<(String, Option<i64>, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        nav_repo::get_sync_health_report(&nconn, today_ist, &held).map_err(|e| e.to_string())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Health worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(report))
}
