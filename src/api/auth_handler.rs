use std::fs;
use std::sync::{Arc, Mutex};

use axum::{
    Json,
    extract::{FromRequestParts, Path, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use tracing::{info, warn};

use crate::repository::{auth_repo, portfolio_repo};
use crate::state::AppState;

const SESSION_COOKIE_NAME: &str = "mf_session";

#[derive(Deserialize)]
pub struct RegisterRequest {
    pub user_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub email: String,
    pub password: String,
}

#[derive(Deserialize)]
pub struct AuthCredentials {
    pub user_id: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub user_id: String,
    pub role: String,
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

/// Axum extractor that guarantees the authenticated caller holds `role == "admin"` in `auth.db`.
pub struct AdminUser {
    pub auth: AuthenticatedUser,
}

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = (StatusCode, Json<ErrorResponse>);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let auth_db = state.auth_db.clone();
        let uid = auth.user_id.clone();

        let is_admin = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let conn = auth_db
                .lock()
                .map_err(|_| "Auth database lock poisoned".to_string())?;
            let profile = auth_repo::get_user_profile(&conn, &uid)?;
            Ok(profile.role == "admin")
        })
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: "Role verification worker panicked".to_string(),
                }),
            )
        })?
        .map_err(|e| (StatusCode::FORBIDDEN, Json(ErrorResponse { error: e })))?;

        if !is_admin {
            return Err((
                StatusCode::FORBIDDEN,
                Json(ErrorResponse {
                    error: "Administrator privileges required".to_string(),
                }),
            ));
        }

        Ok(AdminUser { auth })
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
pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> Response {
    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let raw_user_id = payload.user_id;
    let display_name = payload.display_name;
    let email = payload.email;
    let password = payload.password;

    let result =
        tokio::task::spawn_blocking(move || -> Result<(String, String, Connection), String> {
            let clean_id = auth_repo::normalize_user_id(&raw_user_id)?;
            let (role, hex_key) = {
                let conn = auth_db
                    .lock()
                    .map_err(|_| "Auth database lock poisoned".to_string())?;
                auth_repo::register_user_with_details(
                    &conn,
                    &clean_id,
                    &display_name,
                    &email,
                    &password,
                )?
            };

            let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &clean_id);
            let portfolio_conn = portfolio_repo::init_user_portfolio_db(&db_path, &hex_key)?;
            Ok((clean_id, role, portfolio_conn))
        })
        .await;

    match result {
        Ok(Ok((clean_id, role, portfolio_conn))) => {
            info!(user_id = %clean_id, %role, "New user registered and SQLCipher vault created");
            let token = state.create_session(clean_id.clone(), portfolio_conn);
            let cookie = build_session_cookie(&token, 12 * 60 * 60);
            let msg = if role == "admin" {
                "Administrator account created and encrypted portfolio initialized".to_string()
            } else {
                "Account created and encrypted portfolio initialized".to_string()
            };
            (
                StatusCode::CREATED,
                [(header::SET_COOKIE, cookie)],
                Json(AuthResponse {
                    user_id: clean_id,
                    role,
                    token,
                    message: msg,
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
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<AuthCredentials>,
) -> Response {
    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let raw_user_id = payload.user_id;
    let password = payload.password;

    let result =
        tokio::task::spawn_blocking(move || -> Result<(String, String, Connection), String> {
            let (clean_id, role, hex_key) = {
                let conn = auth_db
                    .lock()
                    .map_err(|_| "Auth database lock poisoned".to_string())?;
                auth_repo::verify_login_and_derive_key(&conn, &raw_user_id, &password)?
            };

            let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &clean_id);
            let portfolio_conn = portfolio_repo::init_user_portfolio_db(&db_path, &hex_key)?;
            Ok((clean_id, role, portfolio_conn))
        })
        .await;

    match result {
        Ok(Ok((clean_id, role, portfolio_conn))) => {
            info!(user_id = %clean_id, %role, "User authenticated and unlocked portfolio DB");
            let token = state.create_session(clean_id.clone(), portfolio_conn);
            let cookie = build_session_cookie(&token, 12 * 60 * 60);
            (
                StatusCode::OK,
                [(header::SET_COOKIE, cookie)],
                Json(AuthResponse {
                    user_id: clean_id,
                    role,
                    token,
                    message: "Login successful".to_string(),
                }),
            )
                .into_response()
        }
        Ok(Err(err_msg)) => {
            warn!(reason = %err_msg, "Failed login attempt");
            (
                StatusCode::UNAUTHORIZED,
                Json(ErrorResponse { error: err_msg }),
            )
                .into_response()
        }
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
pub async fn me(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let uid = auth.user_id.clone();

    let profile = tokio::task::spawn_blocking(move || -> Result<auth_repo::UserProfile, String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        auth_repo::get_user_profile(&conn, &uid)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Session check worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({
        "authenticated": true,
        "user_id": profile.user_id,
        "display_name": profile.display_name,
        "email": profile.email,
        "role": profile.role
    })))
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

// ============================================================================
// ADMIN USER MANAGEMENT ENDPOINTS
// ============================================================================

#[derive(Serialize)]
pub struct AdminUserListItem {
    #[serde(flatten)]
    pub profile: auth_repo::UserProfile,
    pub db_size_bytes: u64,
}

#[derive(Deserialize)]
pub struct UpdateUserRoleRequest {
    pub role: String,
}

#[derive(Deserialize)]
pub struct AdminResetPasswordRequest {
    pub new_password: String,
}

/// `GET /api/admin/users`
pub async fn admin_list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Vec<AdminUserListItem>>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();

    let users = tokio::task::spawn_blocking(move || -> Result<Vec<AdminUserListItem>, String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        let profiles = auth_repo::list_all_users(&conn)?;

        let items = profiles
            .into_iter()
            .map(|profile| {
                let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &profile.user_id);
                let db_size_bytes = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
                AdminUserListItem {
                    profile,
                    db_size_bytes,
                }
            })
            .collect();

        Ok(items)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Admin user list worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(users))
}

/// `POST /api/admin/users/{user_id}/role`
pub async fn admin_update_user_role(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(target_user_id): Path<String>,
    Json(payload): Json<UpdateUserRoleRequest>,
) -> Result<Json<auth_repo::UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let role = payload.role;

    let updated = tokio::task::spawn_blocking(move || -> Result<auth_repo::UserProfile, String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        auth_repo::set_user_role(&conn, &target_user_id, &role)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Admin role update worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(updated))
}

/// `POST /api/admin/users/{user_id}/reset-password`
pub async fn admin_reset_user_password(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(target_user_id): Path<String>,
    Json(payload): Json<AdminResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean_target = auth_repo::normalize_user_id(&target_user_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    state.revoke_other_sessions(&clean_target, "");

    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let new_password = payload.new_password;
    let target_clone = clean_target.clone();

    let rekeyed_existing = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &target_clone);
        auth_repo::admin_reset_user_password_and_rekey(
            &conn,
            &db_path,
            &target_clone,
            &new_password,
        )
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Admin password reset worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    let msg = if rekeyed_existing {
        format!(
            "Password reset for '{}' and existing SQLCipher portfolio DB re-encrypted with zero data loss.",
            clean_target
        )
    } else {
        format!(
            "Password reset for '{}' (portfolio DB will be initialized on next login).",
            clean_target
        )
    };

    Ok(Json(serde_json::json!({ "message": msg })))
}

/// `DELETE /api/admin/users/{user_id}`
pub async fn admin_delete_user(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(target_user_id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean_target = auth_repo::normalize_user_id(&target_user_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    if clean_target == admin.auth.user_id {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "You cannot delete your own currently active admin account".to_string(),
            }),
        ));
    }

    state.revoke_other_sessions(&clean_target, "");

    let auth_db = state.auth_db.clone();
    let data_dir = state.data_dir.clone();
    let target_clone = clean_target.clone();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db
            .lock()
            .map_err(|_| "Auth database lock poisoned".to_string())?;
        auth_repo::delete_user_record(&conn, &target_clone)?;

        let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &target_clone);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = fs::remove_file(format!("{}-shm", db_path.display()));
        Ok(())
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "Admin user deletion worker panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({
        "message": format!("User '{}' and their encrypted portfolio database were deleted", clean_target)
    })))
}
