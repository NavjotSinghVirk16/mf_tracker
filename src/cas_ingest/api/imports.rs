use crate::auth::{AuthenticatedUser, ErrorResponse, OwnerWriteGuard};
use crate::cas_ingest::repository::cas_store::{self, CasImportRecordDto};
use axum::{Json, extract::Path, http::StatusCode};

pub async fn list_cas_imports_handler(_g: OwnerWriteGuard, auth: AuthenticatedUser) -> Result<Json<Vec<CasImportRecordDto>>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<CasImportRecordDto>, String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        cas_store::list_cas_imports(&c)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(items))
}

pub async fn delete_cas_import_handler(_g: OwnerWriteGuard, auth: AuthenticatedUser, Path(import_id): Path<i64>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let (deleted, from_dt, to_dt) = tokio::task::spawn_blocking(move || -> Result<(usize, String, String), String> {
        let mut c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        cas_store::undo_cas_import_by_id(&mut c, import_id)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "deleted_count": deleted, "message": format!("Removed CAS import #{import_id} ({from_dt} → {to_dt}): deleted {deleted} transaction(s).") })))
}
