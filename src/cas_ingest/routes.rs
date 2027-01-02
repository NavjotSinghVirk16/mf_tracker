use super::{api::{imports::*, upload::*}, config::CasIngestConfig};
use crate::state::AppState;
use axum::{Router, extract::DefaultBodyLimit, routing::{delete, get, post}};

pub fn router() -> Router<AppState> {
    let max_bytes = CasIngestConfig::load().max_upload_mb.max(1) * 1024 * 1024;
    Router::new()
        .route("/api/cas/upload", post(upload_cas_pdf).layer(DefaultBodyLimit::max(max_bytes)))
        .route("/api/cas/imports", get(list_cas_imports_handler))
        .route("/api/cas/imports/{id}", delete(delete_cas_import_handler))
        .route("/api/cas/staged", get(list_staged_cas_handler))
        .route("/api/cas/staged/resolve", post(resolve_staged_cas_handler))
        .route("/api/cas/identity-rules", get(list_cas_rules_handler).post(upsert_cas_rule_handler).delete(delete_cas_rule_handler))
}
