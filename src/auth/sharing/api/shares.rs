use crate::auth::guards::extractors::{AuthenticatedUser, ErrorResponse};
use crate::auth::sharing::repository::sharing::*;
use crate::auth::users::repository::{credentials::verify_login_and_derive_key, users::normalize_user_id};
use crate::state::AppState;
use axum::{Json, extract::{Path, Query, State}, http::StatusCode};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct ShareUserRequest { pub viewer_user_id: String, #[serde(default)] pub scopes: ShareScopes }

#[derive(Deserialize)]
pub struct ShareSearchQuery { #[serde(default)] pub q: String, #[serde(default)] pub mode: String }

#[derive(Deserialize)]
pub struct CreateViewRequestPayload { pub owner_user_id: String, #[serde(default)] pub scopes: ShareScopes }

#[derive(Deserialize)]
pub struct ApproveViewRequestPayload { pub username: String, pub password: String, #[serde(default)] pub scopes: ShareScopes }

pub async fn get_portfolio_shares(State(state): State<AppState>, auth: AuthenticatedUser) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, uid) = (state.auth_db.clone(), auth.user_id.clone());
    let payload = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        Ok(serde_json::json!({ "shared_by_me": list_outgoing_shares(&c, &uid)?, "shared_with_me": list_incoming_shares(&c, &uid)?, "incoming_requests": list_incoming_requests(&c, &uid)?, "outgoing_requests": list_outgoing_requests(&c, &uid)? }))
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(payload))
}

pub async fn add_portfolio_share(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<ShareUserRequest>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, owner, viewer_raw) = (state.auth_db.clone(), auth.user_id.clone(), p.viewer_user_id.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        upsert_portfolio_share(&c, &owner, &p.viewer_user_id, p.scopes)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "share_updated", "user_id": viewer_raw.trim().to_lowercase(), "message": format!("@{} shared their portfolio with you", auth.user_id) }).to_string());
    Ok(Json(serde_json::json!({ "message": "Read-only access granted" })))
}

pub async fn remove_portfolio_share(State(state): State<AppState>, auth: AuthenticatedUser, Path(viewer_id): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let clean = normalize_user_id(&viewer_id).map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    state.evict_shared_access(&auth.user_id, &clean);
    let (auth_db, owner, vc) = (state.auth_db.clone(), auth.user_id.clone(), clean.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        revoke_portfolio_share(&c, &owner, &vc)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "share_updated", "user_id": clean, "message": format!("@{} revoked shared portfolio access", auth.user_id) }).to_string());
    Ok(Json(serde_json::json!({ "message": format!("Revoked read-only access for '@{clean}'") })))
}

pub async fn search_share_users(State(state): State<AppState>, auth: AuthenticatedUser, Query(q): Query<ShareSearchQuery>) -> Result<Json<Vec<ShareCandidateDto>>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, caller) = (state.auth_db.clone(), auth.user_id.clone());
    let rows = tokio::task::spawn_blocking(move || -> Result<Vec<ShareCandidateDto>, String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        search_users_for_sharing(&c, &caller, &q.q, &q.mode)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(rows))
}

pub async fn create_share_request_handler(State(state): State<AppState>, auth: AuthenticatedUser, Json(p): Json<CreateViewRequestPayload>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, req, own_raw) = (state.auth_db.clone(), auth.user_id.clone(), p.owner_user_id.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        create_share_request(&c, &req, &p.owner_user_id, p.scopes)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "share_updated", "user_id": own_raw.trim().to_lowercase(), "message": format!("New portfolio view request from @{}", auth.user_id) }).to_string());
    Ok(Json(serde_json::json!({ "message": "View request sent to portfolio owner" })))
}
pub async fn approve_share_request_handler(State(state): State<AppState>, auth: AuthenticatedUser, Path(req_id): Path<String>, Json(p): Json<ApproveViewRequestPayload>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let typed = normalize_user_id(&p.username).map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    if typed != auth.user_id { return Err((StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: "Entered username does not match your account".into() }))); }
    let (auth_db, owner, req_clone) = (state.auth_db.clone(), auth.user_id.clone(), req_id.trim().to_lowercase());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        verify_login_and_derive_key(&c, &owner, &p.password)?;
        upsert_portfolio_share(&c, &owner, &req_id, p.scopes)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::UNAUTHORIZED, Json(ErrorResponse { error: e })))?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "share_updated", "user_id": req_clone, "message": format!("@{} approved your portfolio view request", auth.user_id) }).to_string());
    Ok(Json(serde_json::json!({ "message": "Request approved and read-only access granted" })))
}

pub async fn decline_share_request_handler(State(state): State<AppState>, auth: AuthenticatedUser, Path(other_id): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let (auth_db, caller) = (state.auth_db.clone(), auth.user_id.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
        let _ = decline_or_cancel_request(&c, &caller, &other_id);
        let _ = decline_or_cancel_request(&c, &other_id, &caller);
        Ok(())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Request removed" })))
}
