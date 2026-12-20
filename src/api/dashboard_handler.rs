use axum::{Json, extract::State, http::StatusCode};

use crate::api::auth_handler::{AuthenticatedUser, ErrorResponse};
use crate::models::analytics::DashboardResponse;
use crate::services::report_service;
use crate::state::AppState;

/// `GET /api/dashboard`
/// Loads all transactions from the authenticated user's unlocked SQLCipher portfolio DB,
/// resolves latest & previous trading-day NAVs from `amfi_nav.db`, and computes
/// live holdings valuations, 1-day change, and XIRR.
pub async fn get_dashboard(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<DashboardResponse>, (StatusCode, Json<ErrorResponse>)> {
    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();

    let dashboard_data = tokio::task::spawn_blocking(move || -> Result<DashboardResponse, String> {
        let transactions = {
            let port_conn = portfolio_db
                .lock()
                .map_err(|_| "User portfolio database lock poisoned".to_string())?;
            report_service::load_all_portfolio_transactions(&port_conn)?
        };

        let (nav_by_code, nav_by_isin) = {
            let nav_conn = nav_db
                .lock()
                .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
            report_service::fetch_nav_snapshots(&nav_conn, &transactions)?
        };

        Ok(report_service::calculate_dashboard(
            &transactions,
            &nav_by_code,
            &nav_by_isin,
        ))
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Dashboard calculation worker failed".to_string(),
            }),
        )
    })?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(Json(dashboard_data))
}

#[derive(serde::Deserialize)]
pub struct TransactionFilterParams {
    pub days: Option<i64>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub isin: Option<String>,
    pub folio: Option<String>,
}

/// `GET /api/transactions?days=45`
pub async fn get_transactions(
    auth: AuthenticatedUser,
    axum::extract::Query(q): axum::extract::Query<TransactionFilterParams>,
) -> Result<Json<Vec<crate::repository::portfolio_repo::TransactionRow>>, (StatusCode, Json<ErrorResponse>)> {
    let portfolio_db = auth.portfolio_db.clone();
    // Default to 30 days only when neither `days` nor `from`/`to` is specified
    let days = if q.days.is_none() && q.from.is_none() && q.to.is_none() {
        Some(30)
    } else {
        q.days
    };

    let rows = tokio::task::spawn_blocking(move || {
        let conn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;
        crate::repository::portfolio_repo::query_transactions(
            &conn,
            days,
            q.from.as_deref(),
            q.to.as_deref(),
            q.isin.as_deref(),
            q.folio.as_deref(),
        )
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Transactions query worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(Json(rows))
}
