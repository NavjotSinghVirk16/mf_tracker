use crate::browser_auto::{config::BrowserAutoConfig, services::cams_portal::{CamsPortalRequest, CamsPortalResponse, submit_cams_portal_form}};
use crate::state::{AppState, AuthenticatedUser};
use axum::{Json, extract::State, http::StatusCode};
use serde::Serialize;

#[derive(Serialize)]
pub struct BrowserStatusDto { pub enabled: bool, pub mode: String, pub request_ist_hour: u32, pub request_ist_minute: u32, pub server_tz: String, pub min_from_date: String, pub post_request_retry_delays_secs: Vec<u64> }

pub async fn browser_status_handler(_auth: AuthenticatedUser) -> Result<Json<BrowserStatusDto>, (StatusCode, String)> {
    let cfg = BrowserAutoConfig::load();
    let delays = cfg.effective_post_request_delays();
    let server_tz = crate::utils::configured_tz().name().to_string();
    Ok(Json(BrowserStatusDto { enabled: cfg.is_enabled(), mode: cfg.mode, request_ist_hour: cfg.request_ist_hour, request_ist_minute: cfg.request_ist_minute, server_tz, min_from_date: cfg.min_from_date, post_request_retry_delays_secs: delays }))
}

pub async fn get_schedule_handler(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    let priv_ok = state.identity_provider.as_ref().map(|id| id.can_request_daily_cas(&auth.user_id)).unwrap_or(false);
    crate::browser_auto::repository::schedule_store::get_schedule(&auth.user_id, priv_ok).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

pub async fn save_schedule_handler(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    let priv_ok = state.identity_provider.as_ref().map(|id| id.can_request_daily_cas(&auth.user_id)).unwrap_or(false);
    let dto = crate::browser_auto::repository::schedule_store::upsert_schedule(&auth.user_id, p.enabled, p.interval_days, priv_ok).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let full_from = p.fetch_full_history_now.then(|| BrowserAutoConfig::load().min_from_date);
    if (p.fetch_full_history_now || (dto.enabled.unwrap_or(false) && dto.interval_days > 0 && dto.last_requested_at.is_none()))
        && let Ok(list) = crate::browser_auto::repository::schedule_store::list_active_schedules()
        && let Some(rec) = list.into_iter().find(|r| r.user_id == auth.user_id)
    {
        tokio::spawn(async move { let _ = crate::browser_auto::services::scheduler::run_scheduled_request_with_from(&state, &rec, full_from).await; });
    }
    Ok(Json(dto))
}

pub async fn cams_cas_request_handler(State(state): State<AppState>, auth: AuthenticatedUser, Json(mut payload): Json<CamsPortalRequest>) -> Result<Json<CamsPortalResponse>, (StatusCode, Json<serde_json::Value>)> {
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Browser automation is disabled (BROWSER_MODE=none)" }))));
    }
    if (payload.email.trim().is_empty() || payload.pan.trim().is_empty() || payload.pdf_password.trim().is_empty())
        && let Some(cams) = &state.cams_auto_provider
        && let Ok(creds) = cams.get_cas_credentials(&auth.user_id)
    {
        if payload.email.trim().is_empty() { payload.email = creds.email; }
        if payload.pan.trim().is_empty() { payload.pan = creds.pan; }
        if payload.pdf_password.trim().is_empty() { payload.pdf_password = creds.pdf_password; }
    }
    let rep = submit_cams_portal_form(&cfg, &payload).await.map_err(|e| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))))?;
    if rep.submitted {
        let priv_ok = state.identity_provider.as_ref().map(|id| id.can_request_daily_cas(&auth.user_id)).unwrap_or(false);
        crate::browser_auto::repository::schedule_store::record_submission(&auth.user_id, &format!("CAS Requested ({} → {})", rep.from_date, rep.to_date), priv_ok);
        crate::browser_auto::services::scheduler::schedule_delayed_inbox_sync(state, auth.user_id);
    }
    Ok(Json(rep))
}
