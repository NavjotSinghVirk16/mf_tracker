use std::{convert::Infallible, time::Duration};
use axum::{Json, extract::State, http::StatusCode, response::sse::{Event, KeepAlive, Sse}};
use rusqlite::{Connection, types::ValueRef};
use serde::{Deserialize, Serialize};

use tracing::{debug, info};

use crate::api::auth_handler::{AdminUser, AuthenticatedUser, ErrorResponse, PortfolioViewer};
use crate::repository::nav_repo::{self, SyncHealthReport};
use crate::repository::portfolio_repo;
use crate::services::nav_sync::{BackfillRequest, BackfillSummary, SyncCoordinator};
use crate::state::AppState;

struct NavBroadcastStream(tokio::sync::broadcast::Receiver<String>);

impl futures_util::Stream for NavBroadcastStream {
    type Item = Result<Event, Infallible>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        match self.0.try_recv() {
            Ok(msg) => std::task::Poll::Ready(Some(Ok(Event::default().event("nav_updated").data(msg)))),
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => std::task::Poll::Ready(None),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                let waker = cx.waker().clone();
                let mut rx_clone = self.0.resubscribe();
                tokio::spawn(async move {
                    let _ = rx_clone.recv().await;
                    waker.wake();
                });
                std::task::Poll::Pending
            }
        }
    }
}

pub async fn stream_nav_events(
    State(state): State<AppState>,
    _auth: AuthenticatedUser,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    Sse::new(NavBroadcastStream(state.nav_events_tx.subscribe()))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}

/// `GET /api/health/sync`
/// Backfills any unmapped `scheme_code`s in the user's portfolio DB, then returns
/// AMFI NAV database statistics, 100-day scheme lifecycle counts, recent `sync_runs`,
/// and staleness warnings (>5 days) for any schemes held in the portfolio.
pub async fn get_sync_health(
    State(state): State<AppState>,
    viewer: PortfolioViewer,
) -> Result<Json<SyncHealthReport>, (StatusCode, Json<ErrorResponse>)> {
    let state_clone = state.clone();
    let portfolio_db = viewer.portfolio_db.clone();
    let is_ro = viewer.is_read_only;
    let today_ist = SyncCoordinator::today_ist();

    let report = tokio::task::spawn_blocking(move || -> Result<SyncHealthReport, String> {
        let mut pconn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;
        let nconn = state_clone.open_readonly_nav()?;

        if !is_ro {
            let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);
        }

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

/// `POST /api/sync/backfill` (Admin Only)
/// Triggers an on-demand AMFI NAV sync/backfill guarded by `Semaphore(1)` and immediately
/// backfills any newly resolved `scheme_code`s into the admin's `portfolio.db`.
pub async fn trigger_backfill(
    State(state): State<AppState>,
    admin: AdminUser,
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
    let portfolio_db = admin.auth.portfolio_db.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let (Ok(mut pconn), Ok(nconn)) = (portfolio_db.lock(), nav_db.lock()) {
            let _ = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn);
        }
    })
    .await;

    Ok(Json(summary))
}

// ============================================================================
// ADMIN DATABASE MAINTENANCE & MANUAL SQL CONSOLE ENDPOINTS
// ============================================================================

#[derive(Deserialize)]
pub struct MaintenanceActionRequest {
    pub action: String, // "relink_schemes" | "refresh_lifecycle" | "wal_checkpoint"
}

#[derive(Serialize)]
pub struct MaintenanceActionResponse {
    pub action: String,
    pub message: String,
}

/// `POST /api/admin/maintenance/action` (Admin Only)
/// Executes one-click database fixes:
/// - `relink_schemes`: Re-maps NULL `scheme_code`s and categories from `amfi_nav.db`
/// - `refresh_lifecycle`: Re-runs 100-day scheme lifecycle status classification
/// - `wal_checkpoint`: Truncates WAL logs and runs `VACUUM` on `amfi_nav.db` and `auth.db`
pub async fn run_maintenance_action(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<MaintenanceActionRequest>,
) -> Result<Json<MaintenanceActionResponse>, (StatusCode, Json<ErrorResponse>)> {
    let action = payload.action.trim().to_lowercase();
    info!(admin_user = %admin.auth.user_id, %action, "Executing admin maintenance action");
    let nav_db = state.nav_db.clone();
    let auth_db = state.auth_db.clone();
    let portfolio_db = admin.auth.portfolio_db.clone();
    let today_ist = SyncCoordinator::today_ist();

    let msg = tokio::task::spawn_blocking(move || -> Result<String, String> {
        match action.as_str() {
            "relink_schemes" => {
                let mut pconn = portfolio_db
                    .lock()
                    .map_err(|_| "Portfolio database lock poisoned".to_string())?;
                let nconn = nav_db
                    .lock()
                    .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                let updated = portfolio_repo::backfill_missing_scheme_codes(&mut pconn, &nconn)?;
                Ok(format!(
                    "Scheme code & category relink complete: updated {} transaction rows.",
                    updated
                ))
            }
            "refresh_lifecycle" => {
                let mut nconn = nav_db
                    .lock()
                    .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                let stats = nav_repo::refresh_scheme_lifecycle_statuses(&mut nconn, today_ist)
                    .map_err(|e| format!("Lifecycle refresh failed: {}", e))?;
                Ok(format!(
                    "100-day lifecycle refresh complete: {} schemes reactivated, {} schemes closed.",
                    stats.reactivated_count, stats.closed_count
                ))
            }
            "wal_checkpoint" => {
                {
                    let nconn = nav_db
                        .lock()
                        .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                    nconn
                        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;")
                        .map_err(|e| format!("amfi_nav.db checkpoint failed: {}", e))?;
                }
                {
                    let aconn = auth_db
                        .lock()
                        .map_err(|_| "Auth database lock poisoned".to_string())?;
                    aconn
                        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;")
                        .map_err(|e| format!("auth.db checkpoint failed: {}", e))?;
                }
                Ok("WAL checkpoint & query planner optimization completed cleanly.".to_string())
            }
            _ => Err("Unknown maintenance action. Supported: relink_schemes, refresh_lifecycle, wal_checkpoint".to_string()),
        }
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Maintenance action worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(MaintenanceActionResponse {
        action: payload.action,
        message: msg,
    }))
}

#[derive(Deserialize)]
pub struct AdminSqlRequest {
    pub target_db: String, // "nav" | "auth" | "portfolio"
    pub sql: String,
}

#[derive(Serialize)]
pub struct AdminSqlResponse {
    pub target_db: String,
    pub is_query: bool,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub rows_affected: usize,
    pub truncated: bool,
    pub message: String,
}

/// `POST /api/admin/maintenance/sql` (Admin Only)
/// Executes a manual SQL statement against `amfi_nav.db` (`nav`), `auth.db` (`auth`),
/// or the admin's own unlocked `portfolio.db` (`portfolio`).
pub async fn run_admin_sql(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<AdminSqlRequest>,
) -> Result<Json<AdminSqlResponse>, (StatusCode, Json<ErrorResponse>)> {
    let target = payload.target_db.trim().to_lowercase();
    let sql_trimmed = payload.sql.trim().to_string();
    debug!(admin_user = %admin.auth.user_id, %target, sql = %sql_trimmed, "Executing admin SQL query");

    if sql_trimmed.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "SQL query must not be empty".to_string(),
            }),
        ));
    }

    let db_arc = match target.as_str() {
        "nav" | "amfi_nav.db" => state.nav_db.clone(),
        "auth" | "auth.db" => state.auth_db.clone(),
        "portfolio" | "portfolio.db" => admin.auth.portfolio_db.clone(),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: "Invalid target_db; choose 'nav', 'auth', or 'portfolio'".to_string(),
                }),
            ));
        }
    };

    let target_label = target.clone();
    let resp = tokio::task::spawn_blocking(move || -> Result<AdminSqlResponse, String> {
        let conn = db_arc
            .lock()
            .map_err(|_| "Target database lock poisoned".to_string())?;
        execute_sql_on_conn(&conn, &target_label, &sql_trimmed)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Admin SQL worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(resp))
}

fn execute_sql_on_conn(
    conn: &Connection,
    target_db: &str,
    sql: &str,
) -> Result<AdminSqlResponse, String> {
    const MAX_ROWS: usize = 500;

    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| format!("SQL prepare error: {}", e))?;

    let col_count = stmt.column_count();
    if col_count > 0 {
        let columns: Vec<String> = (0..col_count)
            .map(|i| stmt.column_name(i).unwrap_or("col").to_string())
            .collect();

        let mut rows_iter = stmt
            .query([])
            .map_err(|e| format!("SQL query execution error: {}", e))?;

        let mut rows: Vec<Vec<serde_json::Value>> = Vec::new();
        let mut truncated = false;

        while let Some(row) = rows_iter
            .next()
            .map_err(|e| format!("SQL row fetch error: {}", e))?
        {
            if rows.len() >= MAX_ROWS {
                truncated = true;
                break;
            }
            let mut vals = Vec::with_capacity(col_count);
            for i in 0..col_count {
                let v = match row.get_ref(i).unwrap_or(ValueRef::Null) {
                    ValueRef::Null => serde_json::Value::Null,
                    ValueRef::Integer(n) => serde_json::json!(n),
                    ValueRef::Real(f) => serde_json::json!(f),
                    ValueRef::Text(t) => serde_json::json!(String::from_utf8_lossy(t).to_string()),
                    ValueRef::Blob(b) => serde_json::json!(format!("<BLOB {} bytes>", b.len())),
                };
                vals.push(v);
            }
            rows.push(vals);
        }

        let row_len = rows.len();
        let msg = if truncated {
            format!("Returned first {} rows (truncated at limit).", MAX_ROWS)
        } else {
            format!("Returned {} row(s).", row_len)
        };

        Ok(AdminSqlResponse {
            target_db: target_db.to_string(),
            is_query: true,
            columns,
            rows,
            rows_affected: row_len,
            truncated,
            message: msg,
        })
    } else {
        drop(stmt);
        let affected = conn
            .execute(sql, [])
            .map_err(|e| format!("SQL statement error: {}", e))?;

        Ok(AdminSqlResponse {
            target_db: target_db.to_string(),
            is_query: false,
            columns: Vec::new(),
            rows: Vec::new(),
            rows_affected: affected,
            truncated: false,
            message: format!(
                "Statement executed successfully ({} row(s) affected).",
                affected
            ),
        })
    }
}

#[derive(Deserialize, Serialize)]
pub struct LogLevelPayload {
    pub filter: String,
}

/// `GET /api/admin/log-level` (Admin Only)
pub async fn get_log_level(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Json<LogLevelPayload> {
    let current = state
        .active_log_filter
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "mf_tracker=trace,tower_http=debug".to_string());
    Json(LogLevelPayload { filter: current })
}

/// `POST /api/admin/log-level` (Admin Only)
pub async fn set_log_level(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<LogLevelPayload>,
) -> Result<Json<LogLevelPayload>, (StatusCode, Json<ErrorResponse>)> {
    info!(admin_user = %admin.auth.user_id, new_filter = %payload.filter, "Admin changing runtime log level");
    let applied = state
        .set_log_filter(&payload.filter)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(LogLevelPayload { filter: applied }))
}
