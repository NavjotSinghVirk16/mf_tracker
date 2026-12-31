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

pub async fn get_pending_isin_links_handler(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Vec<crate::nav_sync::repository::isin_links::PendingIsinLinkGroupDto>>, (StatusCode, Json<ErrorResponse>)> {
    let sub_counts = state.subscribed_isin_counts();
    let nav_db = state.nav_db.clone();
    let items = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
        crate::nav_sync::repository::isin_links::list_pending_isin_links(&n, &sub_counts)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(items))
}

pub async fn resolve_isin_link_handler(
    State(state): State<AppState>,
    admin: AdminUser,
    axum::extract::Path(isin): axum::extract::Path<String>,
    Json(payload): Json<crate::nav_sync::repository::isin_links::ResolveIsinLinkInput>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (nav_db, uid) = (state.nav_db.clone(), admin.auth.user_id.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut n = nav_db.lock().map_err(|_| "NAV DB lock poisoned".to_string())?;
        crate::nav_sync::repository::isin_links::resolve_isin_link(&mut n, &isin, &payload, &uid)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let _ = state.relink_all_unlocked_sessions();
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "nav_updated", "message": "ISIN scheme link updated" }).to_string());
    Ok(Json(serde_json::json!({ "message": "ISIN scheme link updated" })))
}
