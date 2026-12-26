use crate::auth::{ErrorResponse, PortfolioViewer};
use crate::portfolio::{analytics::services::{fifo::load_all_portfolio_transactions, nav_lookup::fetch_full_nav_histories}, export::services::xlsx_writer::generate_portfolio_xlsx, ledger::repository::scheme_linker};
use crate::state::AppState;
use axum::{Json, extract::{Query, State}, http::{StatusCode, header}, response::{IntoResponse, Response}};

#[derive(serde::Deserialize)]
pub struct ExportParams { pub from: Option<String>, pub to: Option<String> }

pub async fn export_portfolio_xlsx(State(state): State<AppState>, viewer: PortfolioViewer, Query(q): Query<ExportParams>) -> Result<Response, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_export { return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Export access".into() }))); }
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let (port_db, uid, is_ro) = (viewer.portfolio_db.clone(), viewer.target_user_id.clone(), viewer.is_read_only);
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        if !is_ro { let _ = scheme_linker::backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref()); }
        let txs = load_all_portfolio_transactions(&pc)?;
        let hists = fetch_full_nav_histories(nav_prov.as_ref(), &txs)?;
        generate_portfolio_xlsx(&txs, &hists, q.from.as_deref(), q.to.as_deref())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Export worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let fname = format!("attachment; filename=\"mf_portfolio_ledger_{}_{}.xlsx\"", uid, chrono::Local::now().format("%Y-%m-%d"));
    Ok((StatusCode::OK, [(header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string()), (header::CONTENT_DISPOSITION, fname)], bytes).into_response())
}
