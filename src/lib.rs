pub mod api;
pub mod auth;
pub mod cams_automation;
pub mod config;
pub mod config_loader;
pub mod models;
pub mod parsers;
pub mod repository;
pub mod services;
pub mod state;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
};
use crate::api::{
    cas_handler::{delete_cas_import_handler, list_cas_imports_handler, upload_cas_pdf},
    dashboard_handler::{
        create_transaction_handler, delete_transaction_handler, export_portfolio_xlsx,
        get_capital_gains, get_dashboard, get_portfolio_history, get_portfolio_stats,
        get_transactions, update_transaction_handler,
    },
    sync_handler::{
        get_log_level, get_sync_health, run_admin_sql, run_maintenance_action, set_log_level,
        stream_nav_events, trigger_backfill,
    },
};
use crate::state::AppState;

pub fn build_api_router(shared_state: AppState) -> Router {
    Router::new()
        .route("/api/events", get(stream_nav_events))
        .route("/api/health/sync", get(get_sync_health))
        .route("/api/sync/backfill", post(trigger_backfill))
        .merge(crate::auth::router())
        .route("/api/dashboard", get(get_dashboard))
        .route("/api/capital-gains", get(get_capital_gains))
        .route("/api/transactions", get(get_transactions).post(create_transaction_handler))
        .route("/api/transactions/{id}", put(update_transaction_handler).delete(delete_transaction_handler))
        .route("/api/export/xlsx", get(export_portfolio_xlsx))
        .route("/api/portfolio-history", get(get_portfolio_history))
        .route("/api/portfolio/stats", get(get_portfolio_stats))
        .route("/api/admin/maintenance/action", post(run_maintenance_action))
        .route("/api/admin/maintenance/sql", post(run_admin_sql))
        .route("/api/admin/log-level", get(get_log_level).post(set_log_level))
        .route("/api/cas/upload", post(upload_cas_pdf).layer(DefaultBodyLimit::max(25 * 1024 * 1024)))
        .route("/api/cas/imports", get(list_cas_imports_handler))
        .route("/api/cas/imports/{id}", delete(delete_cas_import_handler))
        .nest("/api/cams-auto", crate::cams_automation::router())
        .with_state(shared_state)
}
