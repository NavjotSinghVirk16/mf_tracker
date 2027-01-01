pub mod admin_ops;
pub mod ai_assistant;
pub mod auth;
pub mod browser_auto;
pub mod cams_automation;
pub mod cas_ingest;
pub mod config;
pub mod config_loader;
pub mod nav_sync;
pub mod portfolio;
pub mod state;
pub mod utils;

use crate::state::AppState;
use axum::Router;

pub fn build_api_router(shared_state: AppState) -> Router {
    Router::new()
        .merge(crate::nav_sync::router())
        .merge(crate::auth::router())
        .merge(crate::admin_ops::router())
        .merge(crate::portfolio::router())
        .merge(crate::cas_ingest::router())
        .nest("/api/cams-auto", crate::cams_automation::router())
        .nest("/api/browser", crate::browser_auto::router())
        .layer(axum::middleware::from_fn_with_state(shared_state.clone(), crate::auth::enforce_password_change_middleware))
        .with_state(shared_state)
}
