use axum::{Json, extract::State, http::StatusCode};

use tracing::{debug, info};

use crate::auth::{AuthenticatedUser, ErrorResponse, OwnerWriteGuard, PortfolioViewer};
use crate::models::analytics::{CapitalGainsResponse, DashboardResponse};
use crate::repository::portfolio_repo;
use crate::services::report_service;
use crate::state::AppState;

/// `GET /api/dashboard`
/// Backfills any previously unmapped `scheme_code`s from `amfi_nav.db`, loads all transactions
/// from the authenticated user's unlocked SQLCipher portfolio DB, resolves latest & previous
/// trading-day NAVs, and computes live holdings valuations, exited funds, 1-day change, and XIRR.
pub async fn get_dashboard(
    State(state): State<AppState>,
    viewer: PortfolioViewer,
) -> Result<Json<DashboardResponse>, (StatusCode, Json<ErrorResponse>)> {
    let state_clone = state.clone();
    let portfolio_db = viewer.portfolio_db.clone();
    let is_ro = viewer.is_read_only;

    let dashboard_data =
        tokio::task::spawn_blocking(move || -> Result<DashboardResponse, String> {
            let mut port_conn = portfolio_db
                .lock()
                .map_err(|_| "User portfolio database lock poisoned".to_string())?;
            let nav_conn = state_clone.open_readonly_nav()?;

            if !is_ro {
                let _ = portfolio_repo::backfill_missing_scheme_codes(&mut port_conn, &nav_conn);
            }
            let transactions = report_service::load_all_portfolio_transactions(&port_conn)?;
            let (nav_by_code, nav_by_isin) =
                report_service::fetch_nav_snapshots(&nav_conn, &transactions)?;

            Ok(report_service::calculate_dashboard(
                &transactions,
                &nav_by_code,
                &nav_by_isin,
            ))
        })
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Dashboard calculation worker failed".into() })))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;

    debug!(viewer = %viewer.viewer_user_id, target = %viewer.target_user_id, "Computed dashboard summary");
    Ok(Json(dashboard_data))
}

#[derive(serde::Deserialize)]
pub struct CapitalGainsParams {
    /// Optional Indian Financial Year filter, e.g. `2025-26` or `2026-27`
    pub fy: Option<String>,
    /// Optional custom annual LTCG exemption limit (defaults to statutory ₹1,25,000 under Sec 112A;
    /// pass e.g. `limit=1000000` to simulate a ₹10,00,000 target harvest threshold).
    pub limit: Option<f64>,
}

/// `GET /api/capital-gains` or `GET /api/capital-gains?fy=2026-27&limit=125000`
/// Computes FIFO lot-level realised capital gains (STCG vs. LTCG) AND FIFO-safe
/// Equity LTCG tax-harvesting candidates.
pub async fn get_capital_gains(
    State(state): State<AppState>,
    viewer: PortfolioViewer,
    axum::extract::Query(q): axum::extract::Query<CapitalGainsParams>,
) -> Result<Json<CapitalGainsResponse>, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_tax {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Tax & Capital Gains access".into() })));
    }
    let state_clone = state.clone();
    let portfolio_db = viewer.portfolio_db.clone();
    let is_ro = viewer.is_read_only;
    let fy_filter = q.fy;
    let custom_limit = q.limit;

    let response = tokio::task::spawn_blocking(move || -> Result<CapitalGainsResponse, String> {
        let mut port_conn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;
        let nav_conn = state_clone.open_readonly_nav()?;

        if !is_ro {
            let _ = portfolio_repo::backfill_missing_scheme_codes(&mut port_conn, &nav_conn);
        }
        let transactions = report_service::load_all_portfolio_transactions(&port_conn)?;
        let (nav_by_code, nav_by_isin) =
            report_service::fetch_nav_snapshots(&nav_conn, &transactions)?;

        Ok(report_service::calculate_capital_gains(
            &transactions,
            &nav_by_code,
            &nav_by_isin,
            fy_filter.as_deref(),
            custom_limit,
        ))
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Capital gains calculation worker failed".to_string(),
            }),
        )
    })?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(Json(response))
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
    viewer: PortfolioViewer,
    axum::extract::Query(q): axum::extract::Query<TransactionFilterParams>,
) -> Result<
    Json<Vec<crate::repository::portfolio_repo::TransactionRow>>,
    (StatusCode, Json<ErrorResponse>),
> {
    if !viewer.scopes.can_transactions {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Transactions Ledger access".into() })));
    }
    let portfolio_db = viewer.portfolio_db.clone();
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

/// `POST /api/transactions`
pub async fn create_transaction_handler(
    State(state): State<AppState>,
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
    Json(payload): Json<portfolio_repo::ManualTransactionInput>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let state_clone = state.clone();
    let port_db = auth.portfolio_db.clone();
    let id = tokio::task::spawn_blocking(move || -> Result<i64, String> {
        let mut pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nconn = state_clone.open_readonly_nav()?;
        let new_id = portfolio_repo::create_manual_transaction(&mut pconn, &payload)?;
        let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);
        Ok(new_id)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".to_string() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    info!(user_id = %auth.user_id, tx_id = id, "Created manual transaction");
    Ok(Json(serde_json::json!({ "id": id, "message": "Transaction added" })))
}

/// `PUT /api/transactions/{id}`
pub async fn update_transaction_handler(
    State(state): State<AppState>,
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
    axum::extract::Path(tx_id): axum::extract::Path<i64>,
    Json(payload): Json<portfolio_repo::ManualTransactionInput>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let state_clone = state.clone();
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let nconn = state_clone.open_readonly_nav()?;
        portfolio_repo::update_transaction(&mut pconn, tx_id, &payload)?;
        let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);
        Ok(())
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".to_string() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Transaction updated" })))
}

/// `DELETE /api/transactions/{id}`
pub async fn delete_transaction_handler(
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
    axum::extract::Path(tx_id): axum::extract::Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        portfolio_repo::delete_transaction(&mut pconn, tx_id)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".to_string() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Transaction deleted" })))
}

#[derive(serde::Deserialize)]
pub struct ExportParams {
    pub from: Option<String>,
    pub to: Option<String>,
}

/// `GET /api/export/xlsx` or `GET /api/export/xlsx?from=2025-01-01&to=2026-12-20`
/// Downloads the complete multi-fund daily valuation ledger as an `.xlsx` spreadsheet
/// with live formulas, merged Folio/ISIN/Fund headers, and daily rolling XIRR.
pub async fn export_portfolio_xlsx(
    State(state): State<AppState>,
    viewer: PortfolioViewer,
    axum::extract::Query(q): axum::extract::Query<ExportParams>,
) -> Result<axum::response::Response, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_export {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Excel export access".into() })));
    }
    use axum::http::header;
    use axum::response::IntoResponse;

    let state_clone = state.clone();
    let portfolio_db = viewer.portfolio_db.clone();
    let user_id = viewer.target_user_id.clone();
    let is_ro = viewer.is_read_only;

    let xlsx_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut port_conn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;
        let nav_conn = state_clone.open_readonly_nav()?;

        if !is_ro {
            let _ = portfolio_repo::backfill_missing_scheme_codes(&mut port_conn, &nav_conn);
        }
        let transactions = report_service::load_all_portfolio_transactions(&port_conn)?;
        let nav_histories =
            crate::services::export_service::fetch_full_nav_histories(&nav_conn, &transactions)?;

        crate::services::export_service::generate_portfolio_xlsx(
            &transactions,
            &nav_histories,
            q.from.as_deref(),
            q.to.as_deref(),
        )
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Excel export worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    let today_str = chrono::Local::now().format("%Y-%m-%d");
    let filename = format!(
        "attachment; filename=\"mf_portfolio_ledger_{}_{}.xlsx\"",
        user_id, today_str
    );

    Ok((
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string(),
            ),
            (header::CONTENT_DISPOSITION, filename),
        ],
        xlsx_bytes,
    )
        .into_response())
}

/// `GET /api/portfolio-history`
pub async fn get_portfolio_history(
    State(state): State<AppState>,
    viewer: PortfolioViewer,
    axum::extract::Query(q): axum::extract::Query<crate::models::analytics::PortfolioHistoryParams>,
) -> Result<
    Json<crate::models::analytics::PortfolioHistoryResponse>,
    (StatusCode, Json<ErrorResponse>),
> {
    if !viewer.scopes.can_chart {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Analytics Chart access".into() })));
    }
    let state_clone = state.clone();
    let portfolio_db = viewer.portfolio_db.clone();
    let is_ro = viewer.is_read_only;

    let history_resp = tokio::task::spawn_blocking(
        move || -> Result<crate::models::analytics::PortfolioHistoryResponse, String> {
            let mut port_conn = portfolio_db
                .lock()
                .map_err(|_| "User portfolio database lock poisoned".to_string())?;
            let nav_conn = state_clone.open_readonly_nav()?;

            if !is_ro {
                let _ = portfolio_repo::backfill_missing_scheme_codes(&mut port_conn, &nav_conn);
            }
            let transactions = report_service::load_all_portfolio_transactions(&port_conn)?;
            let nav_histories = crate::services::export_service::fetch_full_nav_histories(
                &nav_conn,
                &transactions,
            )?;

            report_service::calculate_portfolio_history(&transactions, &nav_histories, &q)
        },
    )
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Portfolio history worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(history_resp))
}

pub async fn get_portfolio_stats(
    auth: AuthenticatedUser,
) -> Result<Json<portfolio_repo::PortfolioAccountStats>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let stats = tokio::task::spawn_blocking(move || -> Result<portfolio_repo::PortfolioAccountStats, String> {
        let pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        portfolio_repo::get_portfolio_account_stats(&pconn)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(stats))
}
