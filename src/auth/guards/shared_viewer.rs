use super::extractors::{AuthenticatedUser, ErrorResponse};
use crate::auth::sharing::{ShareScopes, get_shared_portfolio_access};
use crate::state::AppState;
use axum::{Json, extract::FromRequestParts, http::{StatusCode, request::Parts}};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};

pub struct PortfolioViewer {
    pub viewer_user_id: String, pub target_user_id: String, pub is_read_only: bool,
    pub scopes: ShareScopes, pub portfolio_db: Arc<Mutex<Connection>>,
}

impl FromRequestParts<AppState> for PortfolioViewer {
    type Rejection = (StatusCode, Json<ErrorResponse>);
    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let req_owner = parts.headers.get("x-portfolio-owner").and_then(|v| v.to_str().ok()).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty() && s != &auth.user_id);
        let Some(owner_id) = req_owner else {
            return Ok(Self { viewer_user_id: auth.user_id.clone(), target_user_id: auth.user_id, is_read_only: false, scopes: ShareScopes::default(), portfolio_db: auth.portfolio_db });
        };
        let cached_opt = state.get_cached_shared_db(&auth.token, &owner_id);
        let is_cached = cached_opt.is_some();
        let vault = state.vault_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Vault provider missing".into() })))?;
        let (auth_db, viewer_id, owner_clone) = (state.auth_db.clone(), auth.user_id.clone(), owner_id.clone());
        let (scopes, new_conn_opt) = tokio::task::spawn_blocking(move || -> Result<_, String> {
            let (hex_key, scopes) = { let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?; get_shared_portfolio_access(&aconn, &owner_clone, &viewer_id)? };
            if is_cached { return Ok((scopes, None)); }
            let pconn = vault.open_readonly_vault(&owner_clone, &hex_key)?;
            Ok((scopes, Some(pconn)))
        }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Share worker panicked".into() })))?
          .map_err(|e| (StatusCode::FORBIDDEN, Json(ErrorResponse { error: e })))?;

        let portfolio_db = match (cached_opt, new_conn_opt) {
            (Some(c), _) => c,
            (None, Some(conn)) => state.cache_shared_db(&auth.token, owner_id.clone(), conn),
            (None, None) => return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Failed initializing shared vault connection".into() }))),
        };
        Ok(Self { viewer_user_id: auth.user_id, target_user_id: owner_id, is_read_only: true, scopes, portfolio_db })
    }
}
