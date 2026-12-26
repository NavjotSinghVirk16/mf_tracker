use super::api::handlers::{browser_status_handler, cams_cas_request_handler};
use axum::{Router, routing::{get, post}};

pub fn router<S>() -> Router<S> where S: Clone + Send + Sync + 'static {
    Router::new()
        .route("/status", get(browser_status_handler))
        .route("/cams-cas-request", post(cams_cas_request_handler))
}
