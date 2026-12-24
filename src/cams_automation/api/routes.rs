use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store::{self, UpsertUserCamsSettings, UserCamsSettingsView};
use crate::cams_automation::services::imap_fetcher::ImapSyncReport;
use crate::cams_automation::services::sync::run_imap_sync;
use axum::{http::{header, HeaderMap, StatusCode}, routing::{get, post}, Json, Router};

pub fn router<S>() -> Router<S> where S: Clone + Send + Sync + 'static {
    Router::new()
        .route("/imap-sync", post(trigger_imap_sync_handler))
        .route("/settings", get(get_settings_handler).post(save_settings_handler))
}

async fn resolve_caller_user_id(headers: &HeaderMap) -> Result<String, (StatusCode, String)> {
    let cfg = CamsAutoConfig::from_env().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let me_url = cfg.target_upload_url.replace("/api/cas/upload", "/api/auth/me");
    let mut req = reqwest::Client::new().get(&me_url);
    if let Some(auth) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, auth); }
    if let Some(cookie) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, cookie); }
    let res = req.send().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    if !res.status().is_success() { return Err((StatusCode::UNAUTHORIZED, "Unauthorized".into())); }
    let val: serde_json::Value = res.json().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    val["user_id"].as_str().map(str::to_string).ok_or_else(|| (StatusCode::UNAUTHORIZED, "Missing user_id".into()))
}

async fn get_settings_handler(headers: HeaderMap) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    let uid = resolve_caller_user_id(&headers).await?;
    store::get_user_view(&uid).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn save_settings_handler(headers: HeaderMap, Json(payload): Json<UpsertUserCamsSettings>) -> Result<Json<UserCamsSettingsView>, (StatusCode, String)> {
    let uid = resolve_caller_user_id(&headers).await?;
    store::upsert_user_settings(&uid, &payload).map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn trigger_imap_sync_handler(headers: HeaderMap) -> Result<Json<ImapSyncReport>, (StatusCode, String)> {
    let base_cfg = CamsAutoConfig::from_env().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let cfg = match resolve_caller_user_id(&headers).await {
        Ok(uid) => store::get_user_record(&uid).ok().flatten().map(|r| base_cfg.for_user_record(&r)).unwrap_or(base_cfg),
        Err(_) => base_cfg,
    };
    run_imap_sync(&cfg).await.map(Json).map_err(|e| (StatusCode::BAD_GATEWAY, e))
}
