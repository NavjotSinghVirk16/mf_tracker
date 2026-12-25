use crate::auth::{ErrorResponse, PortfolioViewer};
use crate::portfolio::{analytics::services::{dashboard::calculate_dashboard, fifo::load_all_portfolio_transactions, nav_lookup::fetch_nav_snapshots}, ledger::repository::scheme_linker, models::analytics::DashboardResponse};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};

pub async fn get_dashboard(State(state): State<AppState>, viewer: PortfolioViewer) -> Result<Json<DashboardResponse>, (StatusCode, Json<ErrorResponse>)> {
    let (st, port_db, is_ro) = (state.clone(), viewer.portfolio_db.clone(), viewer.is_read_only);
    let data = tokio::task::spawn_blocking(move || -> Result<DashboardResponse, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nc = st.open_readonly_nav()?;
        if !is_ro { let _ = scheme_linker::backfill_missing_scheme_codes(&mut pc, &nc); }
        let txs = load_all_portfolio_transactions(&pc)?;
        let (by_c, by_i) = fetch_nav_snapshots(&nc, &txs)?;
        Ok(calculate_dashboard(&txs, &by_c, &by_i))
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Dashboard worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(data))
}
