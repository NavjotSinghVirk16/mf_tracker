use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store::{self, UpsertUserCamsSettings, UserCamsSettingsView};
use crate::cams_automation::services::imap_fetcher::ImapSyncReport;
use crate::cams_automation::services::sync::run_imap_sync;
use crate::state::{AppState, AuthenticatedUser};
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imap-sync", post(trigger_imap_sync_handler))
        .route("/settings", get(get_settings_handler).post(save_settings_handler))
}

async fn get_settings_handler(auth: AuthenticatedUser) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    store::get_user_view(&auth.user_id).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn save_settings_handler(auth: AuthenticatedUser, Json(payload): Json<UpsertUserCamsSettings>) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    store::upsert_user_settings(&auth.user_id, &payload).map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn trigger_imap_sync_handler(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<ImapSyncReport>, (StatusCode, Json<serde_json::Value>)> {
    let base_cfg = CamsAutoConfig::from_env()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))))?;
    let rec = store::get_user_record(&auth.user_id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))))?
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Enter your IMAP Email and App Password first." }))))?;
    let uid_opt = Some(auth.user_id.clone());
    let mut cfg = base_cfg.for_user_record(&rec);
    cfg.vault_user = Some(auth.user_id);
    match run_imap_sync(&state, &cfg).await {
        Ok(rep) => {
            if let Some(uid) = &uid_opt {
                store::record_sync_outcome(uid, &format!("Manual: {} PDF(s), {} txns ({} new), {} err(s)", rep.pdfs_processed, rep.total_parsed, rep.inserted_count, rep.errors.len()));
            }
            Ok(Json(rep))
        }
        Err(e) => {
            tracing::error!(user_id = ?uid_opt, host = %cfg.imap_host, port = cfg.imap_port, error = %e, "Manual CAMS IMAP sync failed");
            if let Some(uid) = &uid_opt {
                store::record_sync_outcome(uid, &format!("ERR: {e}"));
            }
            Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))))
        }
    }
}
