use crate::auth::guards::extractors::{AuthenticatedUser, ErrorResponse, session_cookie_name};
use crate::auth::users::repository::{credentials::{register_user_with_details, verify_login_and_derive_key}, users::{get_user_profile, normalize_user_id}};
use crate::state::AppState;
use axum::{Json, extract::State, http::{StatusCode, header}, response::{IntoResponse, Response}};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct RegisterRequest { pub user_id: String, #[serde(default)] pub display_name: String, #[serde(default)] pub email: String, pub password: String }

#[derive(Deserialize)]
pub struct AuthCredentials { pub user_id: String, pub password: String }

#[derive(Serialize)]
pub struct AuthResponse { pub user_id: String, pub role: String, pub token: String, pub must_change_password: bool, pub message: String }

fn session_cookie_max_age_secs() -> i64 {
    crate::auth::config::AuthModuleConfig::load().session_ttl_hours.max(1) as i64 * 3600
}

pub(super) fn is_secure_request(headers: &axum::http::HeaderMap) -> bool {
    if headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).is_some_and(|p| p.trim().eq_ignore_ascii_case("https")) {
        return true;
    }
    if headers.get("forwarded").and_then(|v| v.to_str().ok()).is_some_and(|f| f.to_ascii_lowercase().contains("proto=https")) {
        return true;
    }
    let https_prefix = concat!("https:", "/", "/");
    headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).is_some_and(|o| o.trim().to_ascii_lowercase().starts_with(https_prefix))
}

pub(super) fn build_session_cookie(token: &str, max_age_secs: i64, secure: bool) -> String {
    let name = session_cookie_name();
    let sec = if secure { "; Secure" } else { "" };
    format!("{name}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}{sec}")
}

pub async fn register(State(state): State<AppState>, headers: axum::http::HeaderMap, Json(payload): Json<RegisterRequest>) -> Response {
    let Some(vault) = state.vault_provider.clone() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })).into_response();
    };
    let auth_db = state.auth_db.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(String, String, Connection), String> {
        let clean_id = normalize_user_id(&payload.user_id)?;
        let (role, hex_key) = { let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?; register_user_with_details(&c, &clean_id, &payload.display_name, &payload.email, &payload.password)? };
        let pconn = vault.init_vault(&clean_id, &hex_key)?;
        Ok((clean_id, role, pconn))
    }).await;
    match res {
        Ok(Ok((clean_id, role, pconn))) => {
            let token = state.create_session(clean_id.clone(), pconn);
            let msg = if role == "admin" { "Administrator account created and encrypted portfolio initialized" } else { "Account created and encrypted portfolio initialized" };
            (StatusCode::CREATED, [(header::SET_COOKIE, build_session_cookie(&token, session_cookie_max_age_secs(), is_secure_request(&headers)))], Json(AuthResponse { user_id: clean_id, role, token, must_change_password: false, message: msg.into() })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Registration worker failed".into() })).into_response(),
    }
}
pub async fn login(State(state): State<AppState>, headers: axum::http::HeaderMap, Json(payload): Json<AuthCredentials>) -> Response {
    let Some(vault) = state.vault_provider.clone() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })).into_response();
    };
    let auth_db = state.auth_db.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(String, String, Connection), String> {
        let (clean_id, role, hex_key) = { let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?; verify_login_and_derive_key(&c, &payload.user_id, &payload.password)? };
        let pconn = vault.init_vault(&clean_id, &hex_key)?;
        Ok((clean_id, role, pconn))
    }).await;
    match res {
        Ok(Ok((clean_id, role, pconn))) => {
            let must_change = state.auth_db.lock().ok().and_then(|c| get_user_profile(&c, &clean_id).ok()).map(|p| p.must_change_password).unwrap_or(false);
            let token = state.create_session(clean_id.clone(), pconn);
            (StatusCode::OK, [(header::SET_COOKIE, build_session_cookie(&token, session_cookie_max_age_secs(), is_secure_request(&headers)))], Json(AuthResponse { user_id: clean_id, role, token, must_change_password: must_change, message: "Login successful".into() })).into_response()
        }
        Ok(Err(e)) => (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Auth worker failed".into() })).into_response(),
    }
}

pub async fn logout(State(state): State<AppState>, headers: axum::http::HeaderMap, auth: AuthenticatedUser) -> Response {
    state.remove_session(&auth.token);
    (
        StatusCode::OK,
        [
            (header::SET_COOKIE, build_session_cookie("", 0, is_secure_request(&headers))),
            (header::HeaderName::from_static("clear-site-data"), "\"cache\", \"storage\"".to_string()),
        ],
        Json(serde_json::json!({ "message": "Logged out and portfolio locked" })),
    ).into_response()
}

pub async fn registration_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let count: i64 = state.auth_db.lock().ok()
        .and_then(|c| c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).ok())
        .unwrap_or(1);
    Json(serde_json::json!({ "allowed": count == 0 || cfg.allow_registration }))
}

pub async fn me(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let p = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        get_user_profile(&c, &uid)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Session worker panicked".into() })))?
      .map_err(|e| (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "authenticated": true, "user_id": p.user_id, "display_name": p.display_name, "email": p.email, "role": p.role, "live_updates_enabled": p.live_updates_enabled, "hitl_reversal_level": p.hitl_reversal_level, "preferred_timezone": p.preferred_timezone, "must_change_password": p.must_change_password, "password_change_reason": p.password_change_reason })))
}

