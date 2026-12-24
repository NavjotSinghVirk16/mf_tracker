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

/// Guard for mutating endpoints: rejects requests with `403 Forbidden` if `X-Portfolio-Owner`
/// targets another user's vault so a viewer can never accidentally write to their own vault.
pub struct OwnerWriteGuard;

impl FromRequestParts<AppState> for OwnerWriteGuard {
    type Rejection = (StatusCode, Json<ErrorResponse>);

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let is_delegated = parts
            .headers
            .get("x-portfolio-owner")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_lowercase())
            .is_some_and(|s| !s.is_empty() && s != auth.user_id);
        if is_delegated {
            return Err((
                StatusCode::FORBIDDEN,
                Json(ErrorResponse {
                    error: "Write operations and CAS imports are disabled while viewing a shared portfolio. Switch back to your own vault first.".to_string(),
                }),
            ));
        }
        Ok(OwnerWriteGuard)
    }
}

/// Extractor for read-only routes: opens the caller's own portfolio OR an authorized
/// shared owner's portfolio (when `X-Portfolio-Owner` header is passed) with `query_only = ON`.
pub struct PortfolioViewer {
    pub viewer_user_id: String,
    pub target_user_id: String,
    pub is_read_only: bool,
    pub scopes: auth_repo::ShareScopes,
    pub portfolio_db: Arc<Mutex<Connection>>,
}

impl FromRequestParts<AppState> for PortfolioViewer {
    type Rejection = (StatusCode, Json<ErrorResponse>);

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let requested_owner = parts.headers.get("x-portfolio-owner").and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty() && s != &auth.user_id);

        let Some(owner_id) = requested_owner else {
            return Ok(PortfolioViewer {
                viewer_user_id: auth.user_id.clone(), target_user_id: auth.user_id,
                is_read_only: false, scopes: auth_repo::ShareScopes::default(), portfolio_db: auth.portfolio_db,
            });
        };

        let cached_opt = state.get_cached_shared_db(&auth.token, &owner_id);
        let is_cached = cached_opt.is_some();
        let auth_db = state.auth_db.clone();
        let data_dir = state.data_dir.clone();
        let viewer_id = auth.user_id.clone();
        let owner_clone = owner_id.clone();

        let (scopes, new_conn_opt) = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let (hex_key, scopes) = {
                let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
                auth_repo::get_shared_portfolio_access(&aconn, &owner_clone, &viewer_id)?
            };
            if is_cached { return Ok((scopes, None)); }
            let db_path = portfolio_repo::user_portfolio_db_path(&data_dir, &owner_clone);
            if !db_path.exists() { return Err("Owner has not initialized their portfolio yet".to_string()); }
            let pconn = auth_repo::open_encrypted_db(&db_path, &hex_key)?;
            pconn.execute_batch("PRAGMA query_only = ON;").map_err(|e| format!("Read-only PRAGMA failed: {e}"))?;
            Ok((scopes, Some(pconn)))
        })
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Share worker panicked".into() })))?
        .map_err(|e| (StatusCode::FORBIDDEN, Json(ErrorResponse { error: e })))?;

        let portfolio_db = match (cached_opt, new_conn_opt) {
            (Some(c), _) => c,
            (None, Some(conn)) => state.cache_shared_db(&auth.token, owner_id.clone(), conn),
            _ => unreachable!(),
        };
        Ok(PortfolioViewer { viewer_user_id: auth.user_id, target_user_id: owner_id, is_read_only: true, scopes, portfolio_db })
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

#[derive(Deserialize)]
pub struct ShareUserRequest {
    pub viewer_user_id: String,
    #[serde(default)]
    pub scopes: auth_repo::ShareScopes,
}

#[derive(Deserialize)]
pub struct ShareSearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub mode: String,
}

pub async fn get_portfolio_shares(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let uid = auth.user_id.clone();
    let payload = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        Ok(serde_json::json!({
            "shared_by_me": auth_repo::list_outgoing_shares(&conn, &uid)?,
            "shared_with_me": auth_repo::list_incoming_shares(&conn, &uid)?,
            "incoming_requests": auth_repo::list_incoming_requests(&conn, &uid)?,
            "outgoing_requests": auth_repo::list_outgoing_requests(&conn, &uid)?,
        }))
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(payload))
}

/// `POST /api/auth/shares` — Grant read-only access to another user
pub async fn add_portfolio_share(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(payload): Json<ShareUserRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let owner = auth.user_id.clone();
    let viewer = payload.viewer_user_id;
    let scopes = payload.scopes;
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        auth_repo::upsert_portfolio_share(&conn, &owner, &viewer, scopes)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({ "message": "Read-only access granted" })))
}

/// `DELETE /api/auth/shares/{viewer_id}` — Revoke read-only access immediately
pub async fn remove_portfolio_share(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(viewer_id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean_viewer = auth_repo::normalize_user_id(&viewer_id)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    state.evict_shared_access(&auth.user_id, &clean_viewer);
    let auth_db = state.auth_db.clone();
    let owner = auth.user_id.clone();
    let viewer_clone = clean_viewer.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        auth_repo::revoke_portfolio_share(&conn, &owner, &viewer_clone)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({ "message": format!("Revoked read-only access for '@{}'", clean_viewer) })))
}

pub async fn search_share_users(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    axum::extract::Query(params): axum::extract::Query<ShareSearchQuery>,
) -> Result<Json<Vec<auth_repo::ShareCandidateDto>>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let caller = auth.user_id.clone();
    let matches = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        auth_repo::search_users_for_sharing(&conn, &caller, &params.q, &params.mode)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(matches))
}

#[derive(Deserialize)]
pub struct CreateViewRequestPayload {
    pub owner_user_id: String,
    #[serde(default)]
    pub scopes: auth_repo::ShareScopes,
}

#[derive(Deserialize)]
pub struct ApproveViewRequestPayload {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub scopes: auth_repo::ShareScopes,
}

pub async fn create_share_request_handler(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Json(payload): Json<CreateViewRequestPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let requester = auth.user_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        auth_repo::create_share_request(&conn, &requester, &payload.owner_user_id, payload.scopes)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "View request sent to portfolio owner" })))
}

pub async fn approve_share_request_handler(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(requester_id): Path<String>,
    Json(payload): Json<ApproveViewRequestPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let typed_user = auth_repo::normalize_user_id(&payload.username)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    if typed_user != auth.user_id {
        return Err((StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: "Entered username does not match your account".into() })));
    }
    let auth_db = state.auth_db.clone();
    let owner = auth.user_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        auth_repo::verify_login_and_derive_key(&conn, &owner, &payload.password)?;
        auth_repo::upsert_portfolio_share(&conn, &owner, &requester_id, payload.scopes)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Request approved and read-only access granted" })))
}

pub async fn decline_share_request_handler(
    State(state): State<AppState>,
    auth: AuthenticatedUser,
    Path(other_user_id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let caller = auth.user_id.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let conn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let _ = auth_repo::decline_or_cancel_request(&conn, &caller, &other_user_id);
        let _ = auth_repo::decline_or_cancel_request(&conn, &other_user_id, &caller);
        Ok(())
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Request removed" })))
}
