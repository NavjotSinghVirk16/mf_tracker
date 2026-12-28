use crate::portfolio::ledger::repository::stats::{self, PortfolioAccountStats};
use crate::state::{AuthenticatedUser, ErrorResponse};
use axum::{Json, http::StatusCode};

pub async fn get_portfolio_stats(auth: AuthenticatedUser) -> Result<Json<PortfolioAccountStats>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let st = tokio::task::spawn_blocking(move || -> Result<PortfolioAccountStats, String> {
        let pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        stats::get_portfolio_account_stats(&pc)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(st))
}
