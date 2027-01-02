use super::session::{build_session_cookie, is_secure_request};
use crate::auth::guards::extractors::{AuthenticatedUser, ErrorResponse};
use crate::auth::users::repository::{admin_users::delete_user_record, credentials::{change_user_password_and_rekey, verify_login_and_derive_key}, users::{UserProfile, get_user_profile, update_user_profile}};
use crate::state::AppState;
use axum::{Json, extract::State, http::{StatusCode, header}, response::{IntoResponse, Response}};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: String,
    pub email: String,
    #[serde(default)]
    pub live_updates_enabled: Option<bool>,
    #[serde(default)]
    pub hitl_reversal_level: Option<String>,
    #[serde(default)]
    pub short_horizon_return_mode: Option<String>,
    #[serde(default)]
    pub zoom_return_mode: Option<String>,
    #[serde(default)]
    pub preferred_timezone: Option<String>,
    #[serde(default)]
    pub zero_knowledge_mode: Option<bool>,
    #[serde(default)]
    pub gemini_api_key: Option<String>,
    #[serde(default)]
    pub clear_gemini_api_key: bool,
    #[serde(default)]
    pub ai_features: Option<crate::auth::users::repository::users::AiFeaturePrefs>,
    #[serde(default)]
    pub sec_112a_buffer: Option<f64>,
}

#[derive(serde::Serialize)]
pub struct UserProfileResponse {
    #[serde(flatten)]
    pub profile: UserProfile,
    pub ai_status: Option<crate::state::AiStatusInfo>,
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest { pub current_password: String, pub new_password: String }

#[derive(Deserialize)]
pub struct DeleteOwnAccountRequest { pub password: String }

pub async fn get_profile(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<UserProfileResponse>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let profile = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        get_user_profile(&aconn, &uid)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let ai_status = state.ai_provider.as_ref().map(|ai| ai.status_for_user(&state, &auth.user_id));
    Ok(Json(UserProfileResponse { profile, ai_status }))
}

pub async fn update_profile(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<UpdateProfileRequest>) -> Result<Json<UserProfileResponse>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let profile = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        update_user_profile(&c, &uid, &p.display_name, &p.email, p.live_updates_enabled, p.hitl_reversal_level.as_deref(), p.short_horizon_return_mode.as_deref(), p.zoom_return_mode.as_deref(), p.preferred_timezone.as_deref(), p.zero_knowledge_mode, p.gemini_api_key.as_deref(), p.clear_gemini_api_key, p.ai_features.as_ref(), p.sec_112a_buffer)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let ai_status = state.ai_provider.as_ref().map(|ai| ai.status_for_user(&state, &auth.user_id));
    Ok(Json(UserProfileResponse { profile, ai_status }))
}

pub async fn change_password(State(state): State<AppState>, headers: axum::http::HeaderMap, auth: AuthenticatedUser, Json(p): Json<ChangePasswordRequest>) -> Response {
    let (auth_db, port_db, uid) = (state.auth_db.clone(), auth.portfolio_db.clone(), auth.user_id.clone());
    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        change_user_password_and_rekey(&mut aconn, &pconn, &uid, &p.current_password, &p.new_password)
    }).await;
    match res {
        Ok(Ok(())) => {
            state.revoke_other_sessions(&auth.user_id, "");
            let cookie = build_session_cookie("", 0, is_secure_request(&headers));
            (StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(serde_json::json!({ "message": "Password updated and all sessions signed out. Please sign in with your new password.", "signed_out": true }))).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })).into_response(),
    }
}

pub async fn delete_own_account(State(state): State<AppState>, headers: axum::http::HeaderMap, auth: AuthenticatedUser, Json(p): Json<DeleteOwnAccountRequest>) -> Response {
    let Some(vault) = state.vault_provider.clone() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })).into_response();
    };
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        verify_login_and_derive_key(&aconn, &uid, &p.password)?;
        delete_user_record(&aconn, &uid)?;
        vault.vault_size_and_delete(&uid, true);
        Ok(())
    }).await;
    match res {
        Ok(Ok(())) => {
            state.revoke_other_sessions(&auth.user_id, "");
            let cookie = build_session_cookie("", 0, is_secure_request(&headers));
            (StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(serde_json::json!({ "message": "Account and encrypted portfolio permanently deleted" }))).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Account deletion worker panicked".into() })).into_response(),
    }
}
