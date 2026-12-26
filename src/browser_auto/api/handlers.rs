use crate::browser_auto::{config::BrowserAutoConfig, services::cams_portal::{CamsPortalRequest, CamsPortalResponse, submit_cams_portal_form}};
use axum::{Json, http::{HeaderMap, StatusCode, header}};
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

async fn verify_caller_identity(headers: &HeaderMap) -> Result<(String, bool), (StatusCode, String)> {
    let url = crate::config::AppConfig::loopback_url("/api/auth/me");
    let mut req = reqwest::Client::new().get(&url);
    if let Some(a) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, a); }
    if let Some(c) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, c); }
    let res = req.send().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    if !res.status().is_success() { return Err((StatusCode::UNAUTHORIZED, "Unauthorized".into())); }
    let v: serde_json::Value = res.json().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let uid = v["user_id"].as_str().map(str::to_string).ok_or_else(|| (StatusCode::UNAUTHORIZED, "Missing user_id".into()))?;
    Ok((uid, v["role"].as_str() == Some("admin")))
}

async fn verify_caller(headers: &HeaderMap) -> Result<String, (StatusCode, String)> {
    verify_caller_identity(headers).await.map(|(uid, _)| uid)
}

pub async fn browser_status_handler(headers: HeaderMap) -> Result<Json<BrowserStatusDto>, (StatusCode, String)> {
    verify_caller(&headers).await?;
    let cfg = BrowserAutoConfig::load();
    Ok(Json(BrowserStatusDto { enabled: cfg.is_enabled(), mode: cfg.mode, request_ist_hour: cfg.request_ist_hour, request_ist_minute: cfg.request_ist_minute }))
}

pub async fn get_browser_feature_handler(headers: HeaderMap) -> Result<Json<BrowserFeatureDto>, (StatusCode, String)> {
    let (_, is_admin) = verify_caller_identity(&headers).await?;
    if !is_admin { return Err((StatusCode::FORBIDDEN, "Administrator privileges required".into())); }
    let cfg = BrowserAutoConfig::load();
    let env_locked = std::env::var("BROWSER_AUTO_ENABLED").ok().is_some_and(|s| !s.trim().is_empty());
    Ok(Json(BrowserFeatureDto { enabled: cfg.enabled, backend_configured: cfg.has_browser_backend(), mode: cfg.mode, env_locked }))
}

pub async fn set_browser_feature_handler(headers: HeaderMap, Json(payload): Json<BrowserFeatureDto>) -> Result<Json<BrowserFeatureDto>, (StatusCode, String)> {
    let (_, is_admin) = verify_caller_identity(&headers).await?;
    if !is_admin { return Err((StatusCode::FORBIDDEN, "Administrator privileges required".into())); }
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

pub async fn get_schedule_handler(headers: HeaderMap) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    let uid = verify_caller(&headers).await?;
    crate::browser_auto::repository::schedule_store::get_schedule(&uid).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

pub async fn save_schedule_handler(headers: HeaderMap, Json(p): Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>) -> Result<Json<crate::browser_auto::repository::schedule_store::BrowserScheduleDto>, (StatusCode, String)> {
    let uid = verify_caller(&headers).await?;
    let dto = crate::browser_auto::repository::schedule_store::upsert_schedule(&uid, p.interval_days, p.vault_password.as_deref()).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if dto.interval_days > 0 && dto.last_requested_at.is_none()
        && let Ok(list) = crate::browser_auto::repository::schedule_store::list_active_schedules()
        && let Some(rec) = list.into_iter().find(|r| r.user_id == uid)
    {
        tokio::spawn(async move { let _ = crate::browser_auto::services::scheduler::run_scheduled_request_for_record(&rec).await; });
    }
    Ok(Json(dto))
}

pub async fn cams_cas_request_handler(headers: HeaderMap, Json(mut payload): Json<CamsPortalRequest>) -> Result<Json<CamsPortalResponse>, (StatusCode, Json<serde_json::Value>)> {
    let uid = verify_caller(&headers).await.map_err(|(st, m)| (st, Json(serde_json::json!({ "error": m }))))?;
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Browser automation is disabled (BROWSER_MODE=none)" }))));
    }
    if payload.email.trim().is_empty() || payload.pan.trim().is_empty() || payload.pdf_password.trim().is_empty() {
        let s_url = crate::config::AppConfig::loopback_url("/api/cams-auto/internal/cas-creds");
        let mut req = reqwest::Client::new().get(&s_url);
        if let Some(a) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, a); }
        if let Some(c) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, c); }
        if let Ok(r) = req.send().await && let Ok(v) = r.json::<serde_json::Value>().await {
            if payload.email.trim().is_empty() { payload.email = v["email"].as_str().unwrap_or("").to_string(); }
            if payload.pan.trim().is_empty() { payload.pan = v["pan"].as_str().unwrap_or("").to_string(); }
            if payload.pdf_password.trim().is_empty() { payload.pdf_password = v["pdf_password"].as_str().unwrap_or("").to_string(); }
        }
    }
    let rep = submit_cams_portal_form(&cfg, &payload).await.map_err(|e| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))))?;
    if rep.submitted {
        crate::browser_auto::repository::schedule_store::record_submission(&uid, &format!("CAS Requested ({} → {})", rep.from_date, rep.to_date));
        let tok = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|h| h.strip_prefix("Bearer ")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        crate::browser_auto::services::scheduler::schedule_delayed_inbox_sync(uid, None, tok);
    }
    Ok(Json(rep))
}
