use super::api::{log_level::*, maintenance::*, sql_console::*};
use crate::state::AppState;
use axum::{Router, routing::{get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/maintenance/action", post(run_maintenance_action))
        .route("/api/admin/maintenance/sql", post(run_admin_sql))
        .route("/api/admin/log-level", get(get_log_level).post(set_log_level))
}
