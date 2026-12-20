use std::sync::{Arc, Mutex};

use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::repository::{auth_repo, portfolio_repo};
use crate::state::AppState;

const SESSION_COOKIE_NAME: &str = "mf_session";

#[derive(Deserialize)]
pub struct AuthCredentials {
    pub user_id: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub user_id: String,
    pub token: String,
    pub message: String,
}

#[derive(Serialize)]
pub struct ErrorResponse {
    pub error: String,
}

/// Axum extractor that authenticates incoming requests via either:
/// 1. `Authorization: Bearer <token>` header, or
/// 2. `Cookie: mf_session=<token>`
///
/// Injects `(user_id, unlocked_portfolio_db)` directly into protected handlers.
pub struct AuthenticatedUser {
    pub user_id: String,
    pub token: String,
    pub portfolio_db: Arc<Mutex<Connection>>,
}

impl FromRequestParts<AppState> for AuthenticatedUser {
    type Rejection = (StatusCode, Json<ErrorResponse>);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = extract_session_token(&parts.headers).ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(ErrorResponse {
                    error: "Missing session token".to_string(),
                }),
            )
        })?;

        let (user_id, portfolio_db) = state.get_session(&token).ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(ErrorResponse {
                    error: "Session expired or invalid; please log in again".to_string(),
                }),
            )
        })?;

        Ok(AuthenticatedUser {
            user_id,
            token,
            portfolio_db,
        })
    }
}

fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    if let Some(auth_header) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        if let Some(bearer) = auth_header.strip_prefix("Bearer ") {
            let trimmed = bearer.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }

    if let Some(cookie_header) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie_header.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{}=", SESSION_COOKIE_NAME)) {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }

    None
}

fn build_session_cookie(token: &str, max_age_secs: i64) -> String {
    format!(
        "{}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
        SESSION_COOKIE_NAME, token, max_age_secs
    )
}

/// `POST /api/auth/register`
/// Creates a new user in `auth.db`, initializes their encrypted `users/portfolio_<id>.db`,
/// caches the unlocked connection in `AppState`, and returns a session token + cookie.
pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<AuthCredentials>,
) -> Response {
    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let raw_user_id = payload.user_id;
    let password = payload.password;

    let result = tokio::task::spawn_blocking(move || -> Result<(String, Connection), String> {
        let clean_id = auth_repo::normalize_user_id(&raw_user_id)?;
        let hex_key = {
            let conn = auth_db
                .lock()
                .map_err(|_| "Auth database lock poisoned".to_string())?;
            auth_repo::register_user(&conn, &clean_id, &password)?
        };

        let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &clean_id);
        let portfolio_conn = portfolio_repo::init_user_portfolio_db(&db_path, &hex_key)?;
        Ok((clean_id, portfolio_conn))
    })
    .await;

    match result {
        Ok(Ok((clean_id, portfolio_conn))) => {
            let token = state.create_session(clean_id.clone(), portfolio_conn);
            let cookie = build_session_cookie(&token, 12 * 60 * 60);
            (
                StatusCode::CREATED,
                [(header::SET_COOKIE, cookie)],
                Json(AuthResponse {
                    user_id: clean_id,
                    token,
                    message: "Account created and encrypted portfolio initialized".to_string(),
                }),
            )
                .into_response()
        }
        Ok(Err(err_msg)) => (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: err_msg }),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Registration worker failed".to_string(),
            }),
        )
            .into_response(),
    }
}

/// `POST /api/auth/login`
/// Verifies credentials against `auth.db`, derives the user's SQLCipher key,
/// unlocks `users/portfolio_<id>.db`, and starts an active session.
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<AuthCredentials>,
) -> Response {
    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let raw_user_id = payload.user_id;
    let password = payload.password;

    let result = tokio::task::spawn_blocking(move || -> Result<(String, Connection), String> {
        let (clean_id, hex_key) = {
            let conn = auth_db
                .lock()
                .map_err(|_| "Auth database lock poisoned".to_string())?;
            auth_repo::verify_login_and_derive_key(&conn, &raw_user_id, &password)?
        };

        let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &clean_id);
        let portfolio_conn = portfolio_repo::init_user_portfolio_db(&db_path, &hex_key)?;
        Ok((clean_id, portfolio_conn))
    })
    .await;

    match result {
        Ok(Ok((clean_id, portfolio_conn))) => {
            let token = state.create_session(clean_id.clone(), portfolio_conn);
            let cookie = build_session_cookie(&token, 12 * 60 * 60);
            (
                StatusCode::OK,
                [(header::SET_COOKIE, cookie)],
                Json(AuthResponse {
                    user_id: clean_id,
                    token,
                    message: "Login successful".to_string(),
                }),
            )
                .into_response()
        }
        Ok(Err(err_msg)) => (
            StatusCode::UNAUTHORIZED,
            Json(ErrorResponse { error: err_msg }),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Authentication worker failed".to_string(),
            }),
        )
            .into_response(),
    }
}

/// `POST /api/auth/logout`
/// Removes the session from memory (closing the user's unlocked SQLCipher DB handle) and clears the cookie.
pub async fn logout(State(state): State<AppState>, auth: AuthenticatedUser) -> Response {
    state.remove_session(&auth.token);
    let clear_cookie = build_session_cookie("", 0);
    (
        StatusCode::OK,
        [(header::SET_COOKIE, clear_cookie)],
        Json(serde_json::json!({ "message": "Logged out and portfolio locked" })),
    )
        .into_response()
}

/// `GET /api/auth/me`
/// Confirms whether the current session cookie/token is active.
pub async fn me(auth: AuthenticatedUser) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "authenticated": true,
        "user_id": auth.user_id
    }))
}

#[derive(Serialize)]
pub struct FullUserProfileResponse {
    pub profile: auth_repo::UserProfile,
    pub portfolio_stats: portfolio_repo::PortfolioAccountStats,
}

#[derive(Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: String,
    pub email: String,
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// `GET /api/auth/profile`
pub async fn get_profile(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<FullUserProfileResponse>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let user_id = auth.user_id.clone();

    let resp = tokio::task::spawn_blocking(move || -> Result<FullUserProfileResponse, String> {
        let profile = {
            let conn = auth_db
                .lock()
                .map_err(|_| "Auth database lock poisoned".to_string())?;
            auth_repo::get_user_profile(&conn, &user_id)?
        };
        let portfolio_stats = {
            let pconn = portfolio_db
                .lock()
                .map_err(|_| "Portfolio database lock poisoned".to_string())?;
            portfolio_repo::get_portfolio_account_stats(&pconn)?
        };
        Ok(FullUserProfileResponse {
            profile,
            portfolio_stats,
        })
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Profile worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(resp))
}

/// `POST /api/auth/profile`
pub async fn update_profile(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<auth_repo::UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let user_id = auth.user_id.clone();

    let updated = tokio::task::spawn_blocking(move || -> Result<auth_repo::UserProfile, String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        auth_repo::update_user_profile(&conn, &user_id, &payload.display_name, &payload.email)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Profile update worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(updated))
}

/// `POST /api/auth/change-password`
/// Re-encrypts `users/portfolio_<user_id>.db` via SQLCipher `PRAGMA rekey` and updates `auth.db`.
pub async fn change_password(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let user_id = auth.user_id.clone();
    let current_password = payload.current_password;
    let new_password = payload.new_password;

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let auth_conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        let port_conn = portfolio_db
            .lock()
            .map_err(|_| "Portfolio database lock poisoned".to_string())?;

        auth_repo::change_user_password_and_rekey(
            &auth_conn,
            &port_conn,
            &user_id,
            &current_password,
            &new_password,
        )
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Password change worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    state.revoke_other_sessions(&auth.user_id, &auth.token);

    Ok(Json(serde_json::json!({
        "message": "Vault password updated and SQLCipher portfolio database re-encrypted"
    })))
}
