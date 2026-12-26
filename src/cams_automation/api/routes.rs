use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store::{self, UpsertUserCamsSettings, UserCamsSettingsView};
use crate::cams_automation::services::imap_fetcher::ImapSyncReport;
use crate::cams_automation::services::sync::run_imap_sync;
use axum::{extract::ConnectInfo, http::{header, HeaderMap, StatusCode}, routing::{get, post}, Json, Router};
use std::net::SocketAddr;

#[derive(serde::Deserialize, serde::Serialize)]
pub struct CamsFeatureState {
    pub enabled: bool,
    #[serde(default)]
    pub env_locked: bool,
}

pub fn router<S>() -> Router<S> where S: Clone + Send + Sync + 'static {
    Router::new()
        .route("/imap-sync", post(trigger_imap_sync_handler))
        .route("/settings", get(get_settings_handler).post(save_settings_handler))
        .route("/admin/feature", get(get_admin_feature_handler).post(set_admin_feature_handler))
        .route("/internal/cas-creds", get(get_internal_cas_creds_handler))
}

async fn resolve_caller_identity(headers: &HeaderMap) -> Result<(String, bool), (StatusCode, String)> {
    let cfg = CamsAutoConfig::from_env().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let me_url = cfg.target_upload_url.replace("/api/cas/upload", "/api/auth/me");
    let mut req = reqwest::Client::new().get(&me_url);
    if let Some(auth) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, auth); }
    if let Some(cookie) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, cookie); }
    let res = req.send().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    if !res.status().is_success() { return Err((StatusCode::UNAUTHORIZED, "Unauthorized".into())); }
    let val: serde_json::Value = res.json().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let uid = val["user_id"].as_str().map(str::to_string).ok_or_else(|| (StatusCode::UNAUTHORIZED, "Missing user_id".into()))?;
    let is_admin = val["role"].as_str() == Some("admin");
    Ok((uid, is_admin))
}

async fn resolve_caller_user_id(headers: &HeaderMap) -> Result<String, (StatusCode, String)> {
    resolve_caller_identity(headers).await.map(|(uid, _)| uid)
}

async fn get_settings_handler(headers: HeaderMap) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    let uid = resolve_caller_user_id(&headers).await?;
    store::get_user_view(&uid).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn save_settings_handler(headers: HeaderMap, Json(payload): Json<UpsertUserCamsSettings>) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    let uid = resolve_caller_user_id(&headers).await?;
    store::upsert_user_settings(&uid, &payload).map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn get_internal_cas_creds_handler(ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !addr.ip().is_loopback() || headers.contains_key("x-forwarded-for") || headers.contains_key("x-real-ip") {
        return Err((StatusCode::FORBIDDEN, "Loopback access only".into()));
    }
    let uid = resolve_caller_user_id(&headers).await?;
    let rec = store::get_user_record(&uid).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(match rec {
        Some(r) => serde_json::json!({ "email": r.imap_username, "pan": r.cams_pan, "pdf_password": r.cas_pdf_password, "vault_password": r.vault_password }),
        None => serde_json::json!({ "email": "", "pan": "", "pdf_password": "", "vault_password": "" }),
    }.into())
}


async fn get_admin_feature_handler(headers: HeaderMap) -> Result<Json<CamsFeatureState>, (StatusCode, String)> {
    let (_, is_admin) = resolve_caller_identity(&headers).await?;
    if !is_admin { return Err((StatusCode::FORBIDDEN, "Administrator privileges required".into())); }
    let cfg = CamsAutoConfig::from_env().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let env_locked = std::env::var("CAMS_AUTO_ENABLED").ok().is_some_and(|s| !s.trim().is_empty());
    Ok(Json(CamsFeatureState { enabled: cfg.enabled, env_locked }))
}

async fn set_admin_feature_handler(headers: HeaderMap, Json(payload): Json<CamsFeatureState>) -> Result<Json<CamsFeatureState>, (StatusCode, String)> {
    let (_, is_admin) = resolve_caller_identity(&headers).await?;
    if !is_admin { return Err((StatusCode::FORBIDDEN, "Administrator privileges required".into())); }
    if std::env::var("CAMS_AUTO_ENABLED").ok().is_some_and(|s| !s.trim().is_empty()) {
        return Err((StatusCode::BAD_REQUEST, "CAMS_AUTO_ENABLED is locked by .env; remove it from .env to toggle from UI.".into()));
    }
    let dir = std::env::var("CONFIG_DIR").unwrap_or_else(|_| "./config".into());
    let path = std::path::PathBuf::from(&dir).join("cams_automation.json");
    let mut obj: serde_json::Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    obj["enabled"] = serde_json::Value::Bool(payload.enabled);
    let to_err = |e: Box<dyn std::fmt::Display>| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    std::fs::create_dir_all(&dir).map_err(|e| to_err(Box::new(e)))?;
    let serialized = serde_json::to_string_pretty(&obj).map_err(|e| to_err(Box::new(e)))?;
    std::fs::write(&path, serialized).map_err(|e| to_err(Box::new(e)))?;
    Ok(Json(CamsFeatureState { enabled: payload.enabled, env_locked: false }))
}

async fn trigger_imap_sync_handler(headers: HeaderMap) -> Result<Json<ImapSyncReport>, (StatusCode, Json<serde_json::Value>)> {
    let base_cfg = CamsAutoConfig::from_env()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))))?;
    let uid = resolve_caller_user_id(&headers).await
        .map_err(|(st, msg)| (st, Json(serde_json::json!({ "error": msg }))))?;
    let rec = store::get_user_record(&uid)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e }))))?
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Enter your IMAP Email and App Password first." }))))?;
    let uid_opt = Some(uid);
    let mut cfg = base_cfg.for_user_record(&rec);
    if let Some(tok) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        cfg.auth_bearer_token = Some(tok.to_string());
    }
    match run_imap_sync(&cfg).await {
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
