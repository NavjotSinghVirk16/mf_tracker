use crate::portfolio::{analytics::services::{dashboard::calculate_dashboard, fifo::load_all_portfolio_transactions, nav_lookup::fetch_nav_snapshots}, ledger::backfill_missing_scheme_codes, models::analytics::DashboardResponse};
use crate::state::{AppState, ErrorResponse, PortfolioViewer};
use axum::{Json, extract::State, http::StatusCode};

pub async fn get_dashboard(State(state): State<AppState>, viewer: PortfolioViewer) -> Result<Json<DashboardResponse>, (StatusCode, Json<ErrorResponse>)> {
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let (port_db, is_ro) = (viewer.portfolio_db.clone(), viewer.is_read_only);
    let data = tokio::task::spawn_blocking(move || -> Result<DashboardResponse, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        if !is_ro { let _ = backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref()); }
        let txs = load_all_portfolio_transactions(&pc)?;
        let (by_c, by_i) = fetch_nav_snapshots(nav_prov.as_ref(), &txs)?;
        let mut out = calculate_dashboard(&txs, &by_c, &by_i);
        out.has_ambiguous_txs = crate::portfolio::analytics::services::fifo::has_ambiguous_transactions(&pc);
        Ok(out)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Dashboard worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(data))
}
