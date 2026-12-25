use crate::admin_ops::services::sql_runner::{AdminSqlResponse, execute_sql_on_conn};
use crate::auth::{AdminUser, ErrorResponse};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct AdminSqlRequest { pub target_db: String, pub sql: String }

pub async fn run_admin_sql(
    State(state): State<AppState>,
    admin: AdminUser,
    Json(payload): Json<AdminSqlRequest>,
) -> Result<Json<AdminSqlResponse>, (StatusCode, Json<ErrorResponse>)> {
    let target = payload.target_db.trim().to_lowercase();
    let sql_trimmed = payload.sql.trim().to_string();
    if sql_trimmed.is_empty() {
        return Err((StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "SQL query must not be empty".into() })));
    }
    let db_arc = match target.as_str() {
        "nav" | "amfi_nav.db" => state.nav_db.clone(),
        "auth" | "auth.db" => state.auth_db.clone(),
        "portfolio" | "portfolio.db" => admin.auth.portfolio_db.clone(),
        _ => return Err((StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "Invalid target_db".into() }))),
    };
    let resp = tokio::task::spawn_blocking(move || -> Result<AdminSqlResponse, String> {
        let conn = db_arc.lock().map_err(|_| "Target database lock poisoned".to_string())?;
        execute_sql_on_conn(&conn, &target, &sql_trimmed)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "SQL worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(resp))
}
