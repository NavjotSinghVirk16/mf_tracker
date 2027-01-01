use crate::auth::users::get_user_profile;
use crate::state::AppState;
use axum::{
    Json,
    extract::FromRequestParts,
    http::{HeaderMap, StatusCode, header, request::Parts},
};
use rusqlite::Connection;
use serde::Serialize;
use std::sync::{Arc, Mutex};

pub fn session_cookie_name() -> String {
    crate::auth::config::AuthModuleConfig::load().session_cookie_name
}

#[derive(Serialize)]
pub struct ErrorResponse {
    pub error: String,
}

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
                    error: "Missing session token".into(),
                }),
            )
        })?;
        let (user_id, portfolio_db) = state.get_session(&token).ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(ErrorResponse {
                    error: "Session expired or invalid; please log in again".into(),
                }),
            )
        })?;
        Ok(Self {
            user_id,
            token,
            portfolio_db,
        })
    }
}

pub struct OwnerWriteGuard;
impl FromRequestParts<AppState> for OwnerWriteGuard {
    type Rejection = (StatusCode, Json<ErrorResponse>);
    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let is_delegated = parts
            .headers
            .get("x-portfolio-owner")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_lowercase())
            .is_some_and(|s| !s.is_empty() && s != auth.user_id);
        if is_delegated {
            return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Write operations and CAS imports are disabled while viewing a shared portfolio. Switch back to your own vault first.".into() })));
        }
        Ok(Self)
    }
}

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
        let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
        let is_admin = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let conn = auth_db
                .lock()
                .map_err(|_| "Auth DB lock poisoned".to_string())?;
            Ok(get_user_profile(&conn, &uid)?.role == "admin")
        })
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse {
                    error: "Role check panicked".into(),
                }),
            )
        })?
        .map_err(|e| (StatusCode::FORBIDDEN, Json(ErrorResponse { error: e })))?;
        if !is_admin {
            return Err((
                StatusCode::FORBIDDEN,
                Json(ErrorResponse {
                    error: "Administrator privileges required".into(),
                }),
            ));
        }
        Ok(Self { auth })
    }
}

pub async fn enforce_password_change_middleware(
    axum::extract::State(state): axum::extract::State<AppState>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = req.uri().path();
    if path.starts_with("/api/")
        && !matches!(path, "/api/health" | "/api/ui-config" | "/api/auth/registration-status" | "/api/auth/register" | "/api/auth/login" | "/api/auth/logout" | "/api/auth/me" | "/api/auth/change-password")
        && let Some(tok) = extract_session_token(req.headers())
        && let Some((uid, _)) = state.get_session(&tok)
    {
        let blocked = state.auth_db.lock().ok()
            .and_then(|c| get_user_profile(&c, &uid).ok())
            .map(|p| p.must_change_password)
            .unwrap_or(false);
        if blocked {
            return (StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Password change required before accessing your account".into() })).into_response();
        }
    }
    next.run(req).await
}

fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    if let Some(bearer) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
    {
        let t = bearer.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(cookie_hdr) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        let prefix = format!("{}=", session_cookie_name());
        for part in cookie_hdr.split(';') {
            if let Some(val) = part.trim().strip_prefix(&prefix) {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}
