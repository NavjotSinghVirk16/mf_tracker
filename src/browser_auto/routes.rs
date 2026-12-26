use super::api::handlers::{browser_status_handler, cams_cas_request_handler, get_browser_feature_handler, get_schedule_handler, save_schedule_handler, set_browser_feature_handler};
use axum::{Router, routing::{get, post}};

pub fn router<S>() -> Router<S> where S: Clone + Send + Sync + 'static {
    Router::new()
        .route("/status", get(browser_status_handler))
        .route("/schedule", get(get_schedule_handler).post(save_schedule_handler))
        .route("/cams-cas-request", post(cams_cas_request_handler))
        .route("/admin/feature", get(get_browser_feature_handler).post(set_browser_feature_handler))
}
