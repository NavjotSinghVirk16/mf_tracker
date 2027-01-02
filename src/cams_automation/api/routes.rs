use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store::{self, UpsertUserCamsSettings, UserCamsSettingsView};
use crate::cams_automation::services::imap_fetcher::ImapSyncReport;
use crate::cams_automation::services::sync::run_imap_sync;
use crate::state::{AppState, AuthenticatedUser};
use axum::{extract::State, http::StatusCode, routing::{get, post}, Json, Router};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/imap-sync", post(trigger_imap_sync_handler))
        .route("/flush-staged", post(flush_staged_handler))
        .route("/settings", get(get_settings_handler).post(save_settings_handler))
}

async fn flush_staged_handler(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let queued = store::drain_staged_cas_pdfs(&auth.user_id).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if queued.is_empty() { return Ok(Json(serde_json::json!({ "flushed_pdfs": 0, "inserted_count": 0 }))); }
    let ingest = state.cas_ingest_provider.clone().ok_or((StatusCode::INTERNAL_SERVER_ERROR, "CasIngestProvider missing".into()))?;
    let pwd = store::get_user_record(&auth.user_id).ok().flatten().map(|r| r.cas_pdf_password).filter(|s| !s.is_empty());
    let (st, uid, port_db) = (state.clone(), auth.user_id.clone(), auth.portfolio_db.clone());
    let (flushed_pdfs, inserted_count) = tokio::task::spawn_blocking(move || -> Result<(usize, usize), String> {
        let mut conn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        let (mut pdfs, mut ins) = (0, 0);
        for (fname, bytes) in queued {
            let s = ingest.import_pdf_into_unlocked_vault(&st, &uid, &mut conn, &fname, &bytes, pwd.as_deref())?;
            pdfs += 1; ins += s.inserted_count;
        }
        Ok((pdfs, ins))
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Worker panicked".into()))?.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(serde_json::json!({ "flushed_pdfs": flushed_pdfs, "inserted_count": inserted_count })))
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
