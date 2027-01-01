use super::api::{about::*, configs::*, log_level::*, maintenance::*, sql_console::*};
use crate::state::AppState;
use axum::{Router, routing::{get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/ui-config", get(get_ui_runtime_config))
        .route("/api/about", get(get_about_metadata))
        .route("/api/admin/configs", get(get_all_configs_handler))
        .route("/api/admin/configs/{module}", post(update_module_config_handler))
        .route("/api/admin/maintenance/action", post(run_maintenance_action))
        .route("/api/admin/maintenance/sql", post(run_admin_sql))
        .route("/api/admin/log-level", get(get_log_level).post(set_log_level))
}
