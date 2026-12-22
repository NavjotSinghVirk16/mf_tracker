use axum::{Json, extract::State, http::StatusCode};

use crate::api::auth_handler::{AuthenticatedUser, ErrorResponse};
use crate::repository::nav_repo::{self, SyncHealthReport};
use crate::repository::portfolio_repo;
use crate::services::nav_sync::{BackfillRequest, BackfillSummary, SyncCoordinator};
use crate::state::AppState;

/// `GET /api/health/sync`
/// Backfills any unmapped `scheme_code`s in the user's portfolio DB, then returns
/// AMFI NAV database statistics, 100-day scheme lifecycle counts, recent `sync_runs`,
/// and staleness warnings (>5 days) for any schemes held in the portfolio.
pub async fn get_sync_health(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<SyncHealthReport>, (StatusCode, Json<ErrorResponse>)> {
    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let today_ist = SyncCoordinator::today_ist();

    let report = tokio::task::spawn_blocking(move || -> Result<SyncHealthReport, String> {
        let mut pconn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;
        let nconn = nav_db
            .lock()
            .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;

        let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);

        let mut stmt = pconn
            .prepare(
                "
                SELECT isin, MAX(scheme_code), MAX(fund_name)
                FROM transactions
                GROUP BY isin
                HAVING ROUND(SUM(units), 4) > 0.0001
                ",
            )
            .map_err(|e| format!("Failed querying held portfolio schemes: {}", e))?;

        let held_schemes: Vec<(String, Option<i64>, String)> = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| format!("Failed reading held portfolio schemes: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row read error: {}", e))?;

        nav_repo::get_sync_health_report(&nconn, today_ist, &held_schemes)
            .map_err(|e| format!("Failed building sync health report: {}", e))
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Sync health worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: e }),
        )
    })?;

    Ok(Json(report))
}

/// `POST /api/sync/backfill`
/// Triggers an on-demand AMFI NAV sync/backfill guarded by `Semaphore(1)` and immediately
/// backfills any newly resolved `scheme_code`s into the authenticated user's `portfolio.db`.
pub async fn trigger_backfill(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    payload: Option<Json<BackfillRequest>>,
) -> Result<Json<BackfillSummary>, (StatusCode, Json<ErrorResponse>)> {
    let req = payload.map(|Json(r)| r).unwrap_or_default();

    let summary = state
        .sync_coordinator
        .run_manual_backfill(req)
        .await
        .map_err(|err| {
            let status = if err.contains("already running") {
                StatusCode::CONFLICT
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(ErrorResponse { error: err }))
        })?;

    let nav_db = state.nav_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let (Ok(mut pconn), Ok(nconn)) = (portfolio_db.lock(), nav_db.lock()) {
            let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);
        }
    })
    .await;

    Ok(Json(summary))
}
