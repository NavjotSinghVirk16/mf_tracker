use crate::auth::guards::extractors::{AuthenticatedUser, ErrorResponse};
use crate::auth::users::repository::{credentials::change_user_password_and_rekey, users::{UserProfile, get_user_profile, update_user_profile}};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: String,
    pub email: String,
    #[serde(default)]
    pub live_updates_enabled: Option<bool>,
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest { pub current_password: String, pub new_password: String }

pub async fn get_profile(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let profile = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        get_user_profile(&aconn, &uid)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(profile))
}

pub async fn update_profile(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<UpdateProfileRequest>) -> Result<Json<UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let updated = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        update_user_profile(&c, &uid, &p.display_name, &p.email, p.live_updates_enabled)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(updated))
}

pub async fn change_password(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<ChangePasswordRequest>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, port_db, uid) = (state.auth_db.clone(), auth.portfolio_db.clone(), auth.user_id.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let pconn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        change_user_password_and_rekey(&aconn, &pconn, &uid, &p.current_password, &p.new_password)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    state.revoke_other_sessions(&auth.user_id, &auth.token);
    Ok(Json(serde_json::json!({ "message": "Vault password updated and SQLCipher portfolio database re-encrypted" })))
}
