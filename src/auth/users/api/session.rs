use crate::auth::guards::extractors::{AuthenticatedUser, ErrorResponse, session_cookie_name};
use crate::auth::users::repository::{credentials::{register_user_with_details, verify_login_and_derive_key}, users::{get_user_profile, normalize_user_id}};
use crate::state::AppState;
use axum::{Json, extract::{ConnectInfo, State}, http::{StatusCode, header}, response::{IntoResponse, Response}};
use std::net::SocketAddr;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct RegisterRequest { pub user_id: String, #[serde(default)] pub display_name: String, #[serde(default)] pub email: String, pub password: String }

#[derive(Deserialize)]
pub struct AuthCredentials { pub user_id: String, pub password: String }

#[derive(Serialize)]
pub struct AuthResponse { pub user_id: String, pub role: String, pub token: String, pub message: String }

fn session_cookie_max_age_secs() -> i64 {
    crate::auth::config::AuthModuleConfig::load().session_ttl_hours.max(1) as i64 * 3600
}

fn build_session_cookie(token: &str, max_age_secs: i64) -> String {
    let name = session_cookie_name();
    format!("{name}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age_secs}")
}

pub async fn register(State(state): State<AppState>, Json(payload): Json<RegisterRequest>) -> Response {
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
            (StatusCode::CREATED, [(header::SET_COOKIE, build_session_cookie(&token, session_cookie_max_age_secs()))], Json(AuthResponse { user_id: clean_id, role, token, message: msg.into() })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Registration worker failed".into() })).into_response(),
    }
}
pub async fn login(State(state): State<AppState>, Json(payload): Json<AuthCredentials>) -> Response {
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
            let token = state.create_session(clean_id.clone(), pconn);
            (StatusCode::OK, [(header::SET_COOKIE, build_session_cookie(&token, session_cookie_max_age_secs()))], Json(AuthResponse { user_id: clean_id, role, token, message: "Login successful".into() })).into_response()
        }
        Ok(Err(e)) => (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Auth worker failed".into() })).into_response(),
    }
}

pub async fn logout(State(state): State<AppState>, auth: AuthenticatedUser) -> Response {
    state.remove_session(&auth.token);
    (
        StatusCode::OK,
        [
            (header::SET_COOKIE, build_session_cookie("", 0)),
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
    Ok(Json(serde_json::json!({ "authenticated": true, "user_id": p.user_id, "display_name": p.display_name, "email": p.email, "role": p.role, "live_updates_enabled": p.live_updates_enabled })))
}

#[derive(Deserialize)]
pub struct InternalVaultSessionReq { pub user_id: String }

pub async fn internal_vault_session(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(p): Json<InternalVaultSessionReq>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    if !addr.ip().is_loopback() || headers.contains_key("x-forwarded-for") || headers.contains_key("x-real-ip") {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Loopback access only".into() })));
    }
    let Some(vault) = state.vault_provider.clone() else {
        return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })));
    };
    let (auth_db, raw_uid) = (state.auth_db.clone(), p.user_id.clone());
    let (clean_id, pconn) = tokio::task::spawn_blocking(move || -> Result<(String, Connection), String> {
        let uid = normalize_user_id(&raw_uid)?;
        let hex_key: String = {
            let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
            c.query_row("SELECT portfolio_key_hex FROM users WHERE user_id = ?1", [&uid], |r| r.get(0))
                .map_err(|_| format!("User '{uid}' not found"))?
        };
        if hex_key.len() != 64 { return Err("User vault recovery key not initialized; user must log in once.".into()); }
        let conn = vault.init_vault(&uid, &hex_key)?;
        Ok((uid, conn))
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    let token = state.create_session(clean_id, pconn);
    Ok(Json(serde_json::json!({ "token": token })))
}
