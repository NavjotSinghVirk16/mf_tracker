use crate::browser_auto::{config::BrowserAutoConfig, services::cams_portal::{CamsPortalRequest, CamsPortalResponse, submit_cams_portal_form}};
use axum::{Json, http::{HeaderMap, StatusCode, header}};
use serde::Serialize;

#[derive(Serialize)]
pub struct BrowserStatusDto { pub enabled: bool, pub mode: String }

async fn verify_caller(headers: &HeaderMap) -> Result<String, (StatusCode, String)> {
    let url = crate::config::AppConfig::loopback_url("/api/auth/me");
    let mut req = reqwest::Client::new().get(&url);
    if let Some(a) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, a); }
    if let Some(c) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, c); }
    let res = req.send().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    if !res.status().is_success() { return Err((StatusCode::UNAUTHORIZED, "Unauthorized".into())); }
    let v: serde_json::Value = res.json().await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    v["user_id"].as_str().map(str::to_string).ok_or_else(|| (StatusCode::UNAUTHORIZED, "Missing user_id".into()))
}

pub async fn browser_status_handler(headers: HeaderMap) -> Result<Json<BrowserStatusDto>, (StatusCode, String)> {
    verify_caller(&headers).await?;
    let cfg = BrowserAutoConfig::load();
    Ok(Json(BrowserStatusDto { enabled: cfg.is_enabled(), mode: cfg.mode }))
}

pub async fn cams_cas_request_handler(headers: HeaderMap, Json(mut payload): Json<CamsPortalRequest>) -> Result<Json<CamsPortalResponse>, (StatusCode, Json<serde_json::Value>)> {
    verify_caller(&headers).await.map_err(|(st, m)| (st, Json(serde_json::json!({ "error": m }))))?;
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() {
        return Err((StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Browser automation is disabled (BROWSER_MODE=none)" }))));
    }
    if payload.email.trim().is_empty() || payload.pan.trim().is_empty() {
        let s_url = crate::config::AppConfig::loopback_url("/api/cams-auto/settings");
        let mut req = reqwest::Client::new().get(&s_url);
        if let Some(a) = headers.get(header::AUTHORIZATION) { req = req.header(header::AUTHORIZATION, a); }
        if let Some(c) = headers.get(header::COOKIE) { req = req.header(header::COOKIE, c); }
        if let Ok(r) = req.send().await && let Ok(v) = r.json::<serde_json::Value>().await {
            if payload.email.trim().is_empty() { payload.email = v["imap_username"].as_str().unwrap_or("").to_string(); }
            if payload.pan.trim().is_empty() { payload.pan = v["cams_pan"].as_str().unwrap_or("").to_string(); }
        }
    }
    submit_cams_portal_form(&cfg, &payload).await.map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))))
}
