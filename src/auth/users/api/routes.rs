use super::{admin::*, profile::*, session::*};
use crate::state::AppState;
use axum::{Router, routing::{delete, get, post}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/auth/registration-status", get(registration_status))
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/auth/internal/vault-session", post(internal_vault_session))
        .route("/api/auth/profile", get(get_profile).post(update_profile))
        .route("/api/auth/account", delete(delete_own_account))
        .route("/api/auth/change-password", post(change_password))
        .route("/api/admin/users", get(admin_list_users))
        .route("/api/admin/users/{user_id}", delete(admin_delete_user))
        .route("/api/admin/users/{user_id}/role", post(admin_update_user_role))
        .route("/api/admin/users/{user_id}/reset-password", post(admin_reset_user_password))
        .route("/api/admin/auth/registration", get(get_registration_feature).post(set_registration_feature))
}
