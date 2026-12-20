use axum::{Json, extract::State, http::StatusCode};

use crate::api::auth_handler::{AuthenticatedUser, ErrorResponse};
use crate::models::analytics::{CapitalGainsResponse, DashboardResponse};
use crate::services::report_service;
use crate::state::AppState;

/// `GET /api/dashboard`
/// Loads all transactions from the authenticated user's unlocked SQLCipher portfolio DB,
/// resolves latest & previous trading-day NAVs from `amfi_nav.db`, and computes
/// live holdings valuations, exited funds, 1-day change, and XIRR.
pub async fn get_dashboard(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<DashboardResponse>, (StatusCode, Json<ErrorResponse>)> {
    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();

    let dashboard_data =
        tokio::task::spawn_blocking(move || -> Result<DashboardResponse, String> {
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
    auth: AuthenticatedUser,
    axum::extract::Query(q): axum::extract::Query<CapitalGainsParams>,
) -> Result<Json<CapitalGainsResponse>, (StatusCode, Json<ErrorResponse>)> {
    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let fy_filter = q.fy;
    let custom_limit = q.limit;

    let response = tokio::task::spawn_blocking(move || -> Result<CapitalGainsResponse, String> {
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
    auth: AuthenticatedUser,
    axum::extract::Query(q): axum::extract::Query<TransactionFilterParams>,
) -> Result<
    Json<Vec<crate::repository::portfolio_repo::TransactionRow>>,
    (StatusCode, Json<ErrorResponse>),
> {
    let portfolio_db = auth.portfolio_db.clone();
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
    auth: AuthenticatedUser,
    axum::extract::Query(q): axum::extract::Query<ExportParams>,
) -> Result<axum::response::Response, (StatusCode, Json<ErrorResponse>)> {
    use axum::http::header;
    use axum::response::IntoResponse;

    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let user_id = auth.user_id.clone();

    let xlsx_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let transactions = {
            let port_conn = portfolio_db
                .lock()
                .map_err(|_| "User portfolio database lock poisoned".to_string())?;
            report_service::load_all_portfolio_transactions(&port_conn)?
        };

        let nav_histories = {
            let nav_conn = nav_db
                .lock()
                .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
            crate::services::export_service::fetch_full_nav_histories(&nav_conn, &transactions)?
        };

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
/// Supports slicing & dicing across:
/// - `?period=1Y` (or `1M`, `3M`, `6M`, `YTD`, `3Y`, `5Y`, `ALL`)
/// - `?from=2024-01-01&to=2026-12-20`
/// - `?isin=INF179K01XQ0,INF200K01QX4`
/// - `?folio=11517224 / 19`
/// - `?category=Equity,Hybrid`
/// - `?active_only=true`
/// - `?interval=daily` (`daily`, `weekly`, `monthly`)
pub async fn get_portfolio_history(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    axum::extract::Query(q): axum::extract::Query<crate::models::analytics::PortfolioHistoryParams>,
) -> Result<
    Json<crate::models::analytics::PortfolioHistoryResponse>,
    (StatusCode, Json<ErrorResponse>),
> {
    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();

    let history_resp = tokio::task::spawn_blocking(
        move || -> Result<crate::models::analytics::PortfolioHistoryResponse, String> {
            let transactions = {
                let port_conn = portfolio_db
                    .lock()
                    .map_err(|_| "User portfolio database lock poisoned".to_string())?;
                report_service::load_all_portfolio_transactions(&port_conn)?
            };

            let nav_histories = {
                let nav_conn = nav_db
                    .lock()
                    .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                crate::services::export_service::fetch_full_nav_histories(&nav_conn, &transactions)?
            };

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

#[cfg(test)]
mod tests {
    use axum::{
        Json,
        extract::{FromRequestParts, Query, State},
        http::{Request, StatusCode, header},
    };
    use std::fs;

    use crate::api::auth_handler::{AuthenticatedUser, ErrorResponse};
    use crate::repository::{
        auth_repo::{self, derive_sqlcipher_hex_key},
        nav_repo,
        portfolio_repo::{self, CasTransactionInput},
    };
    use crate::state::AppState;

    /// Helper that unwraps a handler/extractor `Result<T, (StatusCode, Json<ErrorResponse>)>`
    /// without requiring `ErrorResponse` to implement `Debug`.
    fn unwrap_api<T>(res: Result<T, (StatusCode, Json<ErrorResponse>)>, context: &str) -> T {
        match res {
            Ok(val) => val,
            Err((status, Json(err))) => panic!("{} failed ({}): {}", context, status, err.error),
        }
    }

    fn build_test_state(prefix: &str) -> (AppState, String, std::path::PathBuf) {
        let base_dir = std::env::temp_dir().join(format!("mf_tracker_test_{}", prefix));
        let _ = fs::remove_dir_all(&base_dir);
        fs::create_dir_all(&base_dir).unwrap();

        let nav_conn = nav_repo::init_db(base_dir.join("amfi_nav.db")).unwrap();
        let auth_conn =
            auth_repo::init_auth_db(base_dir.join("auth.db"), "admin", "AdminPass123!").unwrap();

        let state = AppState::new(base_dir.clone(), nav_conn, auth_conn);

        // Seed NAV for scheme 118989 (INF179K01XQ0)
        {
            let mut nav = state.nav_db.lock().unwrap();
            let schemes = vec![(
                118989,
                "INF179K01XQ0".to_string(),
                "".to_string(),
                "HDFC Mid Cap Fund - Direct Growth".to_string(),
                "Direct Plan".to_string(),
                "Growth Option".to_string(),
                "HDFC Mutual Fund".to_string(),
                "Equity".to_string(),
                "Equity".to_string(),
                "{}".to_string(),
            )];
            let navs = vec![
                (118989, "2026-12-18".to_string(), 230.0, None, None),
                (118989, "2026-12-19".to_string(), 235.0, None, None),
            ];
            nav_repo::upsert_nav_batch(&mut nav, &schemes, &navs).unwrap();
        }

        // Create unlocked user portfolio DB and seed 2 transactions (1 LTCG buy + 1 partial redemption)
        let key = derive_sqlcipher_hex_key("navjot:UserPass123!", b"0123456789abcdef").unwrap();
        let port_path = portfolio_repo::user_portfolio_db_path(&base_dir, "navjot");
        let mut port_conn = portfolio_repo::init_user_portfolio_db(&port_path, &key).unwrap();

        let txs = vec![
            CasTransactionInput {
                folio_no: "11517224 / 19".to_string(),
                amc_name: "HDFC Mutual Fund".to_string(),
                registrar: "CAMS".to_string(),
                investor_name: "Navjot".to_string(),
                pan: "ABCDE1234F".to_string(),
                kyc_status: "OK".to_string(),
                isin: "INF179K01XQ0".to_string(),
                scheme_code: Some(118989),
                fund_name: "HDFC Mid Cap Fund - Direct Growth".to_string(),
                category: "Equity".to_string(),
                tx_date: "2024-01-10".to_string(),
                tx_type: "Purchase".to_string(),
                description: "Purchase".to_string(),
                units: 100.0,
                nav: 150.0,
                gross_amount: 15000.0,
                stamp_duty: 0.75,
                stt: 0.0,
                net_amount: 14999.25,
                balance_units: Some(100.0),
            },
            CasTransactionInput {
                folio_no: "11517224 / 19".to_string(),
                amc_name: "HDFC Mutual Fund".to_string(),
                registrar: "CAMS".to_string(),
                investor_name: "Navjot".to_string(),
                pan: "ABCDE1234F".to_string(),
                kyc_status: "OK".to_string(),
                isin: "INF179K01XQ0".to_string(),
                scheme_code: Some(118989),
                fund_name: "HDFC Mid Cap Fund - Direct Growth".to_string(),
                category: "Equity".to_string(),
                tx_date: "2026-06-15".to_string(),
                tx_type: "Redemption".to_string(),
                description: "Redemption".to_string(),
                units: -40.0,
                nav: 220.0,
                gross_amount: -8800.0,
                stamp_duty: 0.0,
                stt: 0.09,
                net_amount: -8799.91,
                balance_units: Some(60.0),
            },
        ];

        portfolio_repo::import_cas_transactions(
            &mut port_conn,
            "2024-01-01",
            "2026-12-20",
            b"dummy_pdf",
            &txs,
        )
        .unwrap();

        let token = state.create_session("navjot".to_string(), port_conn);
        (state, token, base_dir)
    }

    #[tokio::test]
    async fn test_capital_gains_and_dashboard_handlers() {
        let (state, token, base_dir) = build_test_state("handlers");

        // 1. Verify AuthenticatedUser extractor rejects missing Bearer token with 401
        let (mut unauth_parts, _) = Request::builder()
            .uri("/api/capital-gains")
            .body(())
            .unwrap()
            .into_parts();
        match AuthenticatedUser::from_request_parts(&mut unauth_parts, &state).await {
            Err((status, _)) => assert_eq!(status, StatusCode::UNAUTHORIZED),
            Ok(_) => panic!("Expected 401 UNAUTHORIZED when Bearer token is missing"),
        }

        // 2. Extract AuthenticatedUser using valid Bearer token
        let (mut auth_parts, _) = Request::builder()
            .uri("/api/capital-gains")
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .body(())
            .unwrap()
            .into_parts();
        let auth_user = unwrap_api(
            AuthenticatedUser::from_request_parts(&mut auth_parts, &state).await,
            "AuthenticatedUser extraction",
        );

        // 3. Call `get_capital_gains` handler directly with `?fy=2026-27&limit=1000000`
        let cg_json = unwrap_api(
            super::get_capital_gains(
                State(state.clone()),
                auth_user,
                Query(super::CapitalGainsParams {
                    fy: Some("2026-27".to_string()),
                    limit: Some(1_000_000.0),
                }),
            )
            .await,
            "get_capital_gains",
        )
        .0;

        // 40 units sold @ net 8799.91 vs cost 6000.00 -> LTCG = 2799.91
        assert_eq!(cg_json.financial_year_filter.as_deref(), Some("2026-27"));
        assert!((cg_json.summary.equity_ltcg - 2799.91).abs() < 1e-2);
        assert_eq!(
            cg_json.tax_harvesting.annual_ltcg_exemption_limit,
            1_000_000.0
        );
        // Remaining 60 units @ latest NAV 235 (14,100) vs cost 9,000 -> 5,100 harvestable LTCG
        assert!((cg_json.tax_harvesting.recommended_harvest_gain - 5100.0).abs() < 1e-2);

        // 4. Call `get_dashboard` handler directly and verify active holdings
        let (mut dash_parts, _) = Request::builder()
            .uri("/api/dashboard")
            .header(header::AUTHORIZATION, format!("Bearer {}", token))
            .body(())
            .unwrap()
            .into_parts();
        let dash_user = unwrap_api(
            AuthenticatedUser::from_request_parts(&mut dash_parts, &state).await,
            "Dashboard AuthenticatedUser extraction",
        );

        let dash_json = unwrap_api(
            super::get_dashboard(State(state), dash_user).await,
            "get_dashboard",
        )
        .0;

        assert_eq!(dash_json.funds.len(), 1);
        assert!((dash_json.funds[0].amount_invested - 9000.0).abs() < 1e-2);
        assert!((dash_json.funds[0].current_value - 14100.0).abs() < 1e-2);

        let _ = fs::remove_dir_all(&base_dir);
    }
}
