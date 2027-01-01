use crate::auth::guards::extractors::{AdminUser, ErrorResponse};
use crate::auth::users::repository::{admin_users::{admin_reset_user_password_and_rekey, delete_user_record, list_all_users, set_user_role}, users::{UserProfile, normalize_user_id}};
use crate::state::AppState;
use axum::{Json, extract::{Path, State}, http::StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct AdminUserListItem { #[serde(flatten)] pub profile: UserProfile, pub db_size_bytes: u64 }

#[derive(Deserialize)]
pub struct UpdateUserRoleRequest { pub role: String }

#[derive(Deserialize)]
pub struct AdminResetPasswordRequest { pub new_password: String }

#[derive(Deserialize)]
pub struct UpdateDailyCasPrivilegeRequest { pub allow_daily_cas_requests: bool }

pub async fn admin_update_daily_cas_privilege(State(state): State<AppState>, _admin: AdminUser, Path(target): Path<String>, Json(p): Json<UpdateDailyCasPrivilegeRequest>) -> Result<Json<UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let updated = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        crate::auth::users::repository::admin_users::set_user_daily_cas_privilege(&c, &target, p.allow_daily_cas_requests)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(updated))
}

pub async fn admin_list_users(State(state): State<AppState>, _admin: AdminUser) -> Result<Json<Vec<AdminUserListItem>>, (StatusCode, Json<ErrorResponse>)> {
    let vault = state.vault_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })))?;
    let auth_db = state.auth_db.clone();
    let users = tokio::task::spawn_blocking(move || -> Result<Vec<AdminUserListItem>, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        Ok(list_all_users(&c)?.into_iter().map(|profile| {
            let db_size_bytes = vault.vault_size_and_delete(&profile.user_id, false);
            AdminUserListItem { profile, db_size_bytes }
        }).collect())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(users))
}

pub async fn admin_update_user_role(State(state): State<AppState>, _admin: AdminUser, Path(target): Path<String>, Json(p): Json<UpdateUserRoleRequest>) -> Result<Json<UserProfile>, (StatusCode, Json<ErrorResponse>)> {
    let auth_db = state.auth_db.clone();
    let updated = tokio::task::spawn_blocking(move || -> Result<UserProfile, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        set_user_role(&c, &target, &p.role)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(updated))
}

pub async fn admin_reset_user_password(State(state): State<AppState>, _admin: AdminUser, Path(target): Path<String>, Json(p): Json<AdminResetPasswordRequest>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean = normalize_user_id(&target).map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    state.revoke_other_sessions(&clean, "");
    let (auth_db, data_dir, tc) = (state.auth_db.clone(), state.data_dir.clone(), clean.clone());
    let rekeyed = tokio::task::spawn_blocking(move || -> Result<bool, String> {
        let mut c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let safe: String = tc.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' }).collect();
        admin_reset_user_password_and_rekey(&mut c, data_dir.join("users").join(format!("portfolio_{safe}.db")), &tc, &p.new_password)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let msg = if rekeyed { format!("Password reset for '{clean}' and existing SQLCipher portfolio DB re-encrypted with zero data loss.") } else { format!("Password reset for '{clean}' (portfolio DB will be initialized on next login).") };
    Ok(Json(serde_json::json!({ "message": msg })))
}

pub async fn admin_delete_user(State(state): State<AppState>, admin: AdminUser, Path(target): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean = normalize_user_id(&target).map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    if clean == admin.auth.user_id { return Err((StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "You cannot delete your own currently active admin account".into() }))); }
    let vault = state.vault_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })))?;
    state.revoke_other_sessions(&clean, "");
    let (auth_db, tc) = (state.auth_db.clone(), clean.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        delete_user_record(&c, &tc)?;
        vault.vault_size_and_delete(&tc, true);
        Ok(())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": format!("User '{clean}' and their encrypted portfolio database were deleted") })))
}
