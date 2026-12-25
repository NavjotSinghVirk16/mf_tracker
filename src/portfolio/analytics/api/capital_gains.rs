use crate::auth::{ErrorResponse, PortfolioViewer};
use crate::portfolio::{analytics::services::{capital_gains::calculate_capital_gains, fifo::load_all_portfolio_transactions, nav_lookup::fetch_nav_snapshots}, ledger::repository::scheme_linker, models::analytics::CapitalGainsResponse};
use crate::state::AppState;
use axum::{Json, extract::{Query, State}, http::StatusCode};

#[derive(serde::Deserialize)]
pub struct CapitalGainsParams { pub fy: Option<String>, pub limit: Option<f64> }

pub async fn get_capital_gains(State(state): State<AppState>, viewer: PortfolioViewer, Query(q): Query<CapitalGainsParams>) -> Result<Json<CapitalGainsResponse>, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_tax { return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Tax access".into() }))); }
    let (st, port_db, is_ro) = (state.clone(), viewer.portfolio_db.clone(), viewer.is_read_only);
    let resp = tokio::task::spawn_blocking(move || -> Result<CapitalGainsResponse, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nc = st.open_readonly_nav()?;
        if !is_ro { let _ = scheme_linker::backfill_missing_scheme_codes(&mut pc, &nc); }
        let txs = load_all_portfolio_transactions(&pc)?;
        let (by_c, by_i) = fetch_nav_snapshots(&nc, &txs)?;
        Ok(calculate_capital_gains(&txs, &by_c, &by_i, q.fy.as_deref(), q.limit))
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Tax worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(resp))
}
