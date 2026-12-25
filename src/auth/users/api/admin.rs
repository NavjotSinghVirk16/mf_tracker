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

#[derive(Deserialize, Serialize)]
pub struct RegistrationFeatureDto { pub enabled: bool, #[serde(default)] pub env_locked: bool }

pub async fn get_registration_feature(_admin: AdminUser) -> Json<RegistrationFeatureDto> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let env_locked = std::env::var("AUTH_ALLOW_REGISTRATION").ok().is_some_and(|s| !s.trim().is_empty());
    Json(RegistrationFeatureDto { enabled: cfg.allow_registration, env_locked })
}

pub async fn set_registration_feature(_admin: AdminUser, Json(p): Json<RegistrationFeatureDto>) -> Result<Json<RegistrationFeatureDto>, (StatusCode, Json<ErrorResponse>)> {
    if std::env::var("AUTH_ALLOW_REGISTRATION").ok().is_some_and(|s| !s.trim().is_empty()) {
        return Err((StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "AUTH_ALLOW_REGISTRATION is locked by .env; remove it from .env to toggle from UI.".into() })));
    }
    let dir = std::env::var("CONFIG_DIR").unwrap_or_else(|_| "./config".into());
    let path = std::path::PathBuf::from(&dir).join("auth.json");
    let mut obj: serde_json::Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    obj["allow_registration"] = serde_json::Value::Bool(p.enabled);
    std::fs::create_dir_all(&dir).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e.to_string() })))?;
    std::fs::write(&path, serde_json::to_string_pretty(&obj).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e.to_string() })))?).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e.to_string() })))?;
    Ok(Json(RegistrationFeatureDto { enabled: p.enabled, env_locked: false }))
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
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let safe: String = tc.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' }).collect();
        admin_reset_user_password_and_rekey(&c, data_dir.join("users").join(format!("portfolio_{safe}.db")), &tc, &p.new_password)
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
