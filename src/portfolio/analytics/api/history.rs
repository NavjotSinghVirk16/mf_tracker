use crate::portfolio::{analytics::services::{fifo::load_all_portfolio_transactions, history::calculate_portfolio_history_with_mode, nav_lookup::fetch_full_nav_histories}, ledger::backfill_missing_scheme_codes, models::analytics::{PortfolioHistoryParams, PortfolioHistoryResponse}};
use crate::state::{AppState, ErrorResponse, PortfolioViewer};
use axum::{Json, extract::{Query, State}, http::StatusCode};

pub async fn get_portfolio_history(State(state): State<AppState>, viewer: PortfolioViewer, Query(q): Query<PortfolioHistoryParams>) -> Result<Json<PortfolioHistoryResponse>, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_chart { return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Chart access".into() }))); }
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let (ret_mode, zoom_mode) = state.identity_provider.as_ref().map(|id| id.get_user_return_modes(&viewer.viewer_user_id)).unwrap_or_else(|| ("simple_under_1y".into(), "keep_portfolio_mode".into()));
    let (port_db, is_ro) = (viewer.portfolio_db.clone(), viewer.is_read_only);
    let resp = tokio::task::spawn_blocking(move || -> Result<PortfolioHistoryResponse, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        if !is_ro { let _ = backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref()); }
        let txs = load_all_portfolio_transactions(&pc)?;
        let hists = fetch_full_nav_histories(nav_prov.as_ref(), &txs)?;
        let mut out = calculate_portfolio_history_with_mode(&txs, &hists, &q, &ret_mode, &zoom_mode)?;
        out.summary.has_ambiguous_txs = crate::portfolio::analytics::services::fifo::has_ambiguous_transactions(&pc);
        Ok(out)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "History worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(resp))
}
