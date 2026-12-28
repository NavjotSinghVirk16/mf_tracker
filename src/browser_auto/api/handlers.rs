use crate::browser_auto::{config::BrowserAutoConfig, services::cams_portal::{CamsPortalRequest, CamsPortalResponse, submit_cams_portal_form}};
use crate::state::{AdminUser, AppState, AuthenticatedUser};
use axum::{Json, extract::State, http::StatusCode};
use serde::Serialize;

#[derive(Serialize)]
pub struct BrowserStatusDto { pub enabled: bool, pub mode: String, pub request_ist_hour: u32, pub request_ist_minute: u32 }

#[derive(serde::Deserialize, Serialize)]
pub struct BrowserFeatureDto {
    pub enabled: bool,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub backend_configured: bool,
    #[serde(default)]
    pub env_locked: bool,
}

pub async fn browser_status_handler(_auth: AuthenticatedUser) -> Result<Json<BrowserStatusDto>, (StatusCode, String)> {
    let cfg = BrowserAutoConfig::load();
    Ok(Json(BrowserStatusDto { enabled: cfg.is_enabled(), mode: cfg.mode, request_ist_hour: cfg.request_ist_hour, request_ist_minute: cfg.request_ist_minute }))
}

pub async fn get_browser_feature_handler(_admin: AdminUser) -> Result<Json<BrowserFeatureDto>, (StatusCode, String)> {
    let cfg = BrowserAutoConfig::load();
    let env_locked = std::env::var("BROWSER_AUTO_ENABLED").ok().is_some_and(|s| !s.trim().is_empty());
    Ok(Json(BrowserFeatureDto { enabled: cfg.enabled, backend_configured: cfg.has_browser_backend(), mode: cfg.mode, env_locked }))
}

pub async fn set_browser_feature_handler(_admin: AdminUser, Json(payload): Json<BrowserFeatureDto>) -> Result<Json<BrowserFeatureDto>, (StatusCode, String)> {
    if std::env::var("BROWSER_AUTO_ENABLED").ok().is_some_and(|s| !s.trim().is_empty()) {
        return Err((StatusCode::BAD_REQUEST, "BROWSER_AUTO_ENABLED is locked by .env; remove it from .env to toggle from UI.".into()));
    }
    let dir = std::env::var("CONFIG_DIR").unwrap_or_else(|_| "./config".into());
    let path = std::path::PathBuf::from(&dir).join("browser_auto.json");
    let mut obj: serde_json::Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    obj["enabled"] = serde_json::Value::Bool(payload.enabled);
    std::fs::create_dir_all(&dir).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let body = serde_json::to_string_pretty(&obj).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    std::fs::write(&path, body).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let cfg = BrowserAutoConfig::load();
    Ok(Json(BrowserFeatureDto { enabled: cfg.enabled, backend_configured: cfg.has_browser_backend(), mode: cfg.mode, env_locked: false }))
}

pub async fn get_schedule_handler(auth: AuthenticatedUser) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    crate::browser_auto::repository::schedule_store::get_schedule(&auth.user_id).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

pub async fn save_schedule_handler(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    let dto = crate::browser_auto::repository::schedule_store::upsert_schedule(&auth.user_id, p.interval_days, p.vault_password.as_deref()).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if dto.interval_days > 0 && dto.last_requested_at.is_none()
        && let Ok(list) = crate::browser_auto::repository::schedule_store::list_active_schedules()
        && let Some(rec) = list.into_iter().find(|r| r.user_id == auth.user_id)
    {
        tokio::spawn(async move { let _ = crate::browser_auto::services::scheduler::run_scheduled_request_for_record(&state, &rec).await; });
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
        crate::browser_auto::repository::schedule_store::record_submission(&auth.user_id, &format!("CAS Requested ({} → {})", rep.from_date, rep.to_date));
        crate::browser_auto::services::scheduler::schedule_delayed_inbox_sync(state, auth.user_id);
    }
    Ok(Json(rep))
}
