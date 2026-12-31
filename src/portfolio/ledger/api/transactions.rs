use crate::portfolio::{config::PortfolioConfig, ledger::repository::{scheme_linker, transactions::{self, ManualTransactionInput, TransactionRow, TxMutationError}}};
use crate::state::{AppState, AuthenticatedUser, ErrorResponse, OwnerWriteGuard, PortfolioViewer};
use axum::{Json, extract::{Path, Query, State}, http::StatusCode};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct TransactionFilterParams {
    pub days: Option<i64>, pub from: Option<String>, pub to: Option<String>, pub isin: Option<String>, pub folio: Option<String>,
}

pub async fn get_transactions(viewer: PortfolioViewer, Query(q): Query<TransactionFilterParams>) -> Result<Json<Vec<TransactionRow>>, (StatusCode, Json<ErrorResponse>)> {
    if !viewer.scopes.can_transactions {
        return Err((StatusCode::FORBIDDEN, Json(ErrorResponse { error: "Owner has not granted Transactions Ledger access".into() })));
    }
    let port_db = viewer.portfolio_db.clone();
    let days = if q.days.is_none() && q.from.is_none() && q.to.is_none() { Some(PortfolioConfig::load().default_tx_days) } else { q.days };
    let rows = tokio::task::spawn_blocking(move || {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        transactions::query_transactions(&c, days, q.from.as_deref(), q.to.as_deref(), q.isin.as_deref(), q.folio.as_deref())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(rows))
}
fn map_tx_err(e: TxMutationError) -> (StatusCode, Json<ErrorResponse>) {
    match e {
        TxMutationError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorResponse { error: msg })),
        TxMutationError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: msg })),
        TxMutationError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: msg })),
    }
}

pub async fn create_transaction_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Json(p): Json<ManualTransactionInput>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    let id = tokio::task::spawn_blocking(move || -> Result<i64, TxMutationError> {
        let mut pc = port_db.lock().map_err(|_| TxMutationError::Internal("Portfolio DB lock poisoned".into()))?;
        let new_id = transactions::create_manual_transaction(&mut pc, &p)?;
        let _ = scheme_linker::backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref());
        Ok(new_id)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(map_tx_err)?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "tx_updated", "user_id": auth.user_id, "message": "Transaction added" }).to_string());
    Ok(Json(serde_json::json!({ "id": id, "message": "Transaction added" })))
}

pub async fn update_transaction_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Path(tx_id): Path<i64>, Json(p): Json<ManualTransactionInput>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), TxMutationError> {
        let mut pc = port_db.lock().map_err(|_| TxMutationError::Internal("Portfolio DB lock poisoned".into()))?;
        transactions::update_transaction(&mut pc, tx_id, &p)?;
        let _ = scheme_linker::backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref());
        Ok(())
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(map_tx_err)?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "tx_updated", "user_id": auth.user_id, "message": "Transaction updated" }).to_string());
    Ok(Json(serde_json::json!({ "message": "Transaction updated" })))
}

pub async fn delete_transaction_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Path(tx_id): Path<i64>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), TxMutationError> {
        let mut pc = port_db.lock().map_err(|_| TxMutationError::Internal("Portfolio DB lock poisoned".into()))?;
        transactions::delete_transaction(&mut pc, tx_id)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(map_tx_err)?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "tx_updated", "user_id": auth.user_id, "message": "Transaction deleted" }).to_string());
    Ok(Json(serde_json::json!({ "message": "Transaction deleted" })))
}
pub async fn relink_schemes_handler(
    State(state): State<AppState>,
    _g: OwnerWriteGuard,
    auth: AuthenticatedUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    let updated = tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        scheme_linker::backfill_missing_scheme_codes(&mut pc, nav_prov.as_ref())
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    Ok(Json(serde_json::json!({
        "updated": updated,
        "message": format!("Scheme code & category relink complete: updated {updated} transaction rows.")
    })))
}

pub async fn get_pending_reviews_handler(auth: AuthenticatedUser) -> Result<Json<Vec<transactions::PendingReviewItem>>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<transactions::PendingReviewItem>, String> {
        let pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        transactions::list_pending_reviews(&pc)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: e })))?;
    Ok(Json(items))
}

pub async fn resolve_pending_review_handler(
    State(state): State<AppState>,
    _g: OwnerWriteGuard,
    auth: AuthenticatedUser,
    Path(tx_id): Path<i64>,
    Json(p): Json<transactions::ResolveReviewInput>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let act = tokio::task::spawn_blocking(move || -> Result<String, TxMutationError> {
        let mut pc = port_db.lock().map_err(|_| TxMutationError::Internal("Portfolio DB lock poisoned".into()))?;
        transactions::resolve_review_tx(&mut pc, tx_id, &p)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(map_tx_err)?;
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "tx_updated", "user_id": auth.user_id, "message": "Review item resolved" }).to_string());
    Ok(Json(serde_json::json!({ "action": act, "message": "Review item updated" })))
}

#[derive(Deserialize)]
pub struct SnapshotPageQuery { pub page: Option<i64> }

pub async fn get_review_snapshot_handler(auth: AuthenticatedUser, Path(tx_id): Path<i64>, Query(q): Query<SnapshotPageQuery>) -> Result<axum::response::Response, (StatusCode, Json<ErrorResponse>)> {
    use axum::response::IntoResponse;
    let port_db = auth.portfolio_db.clone();
    let (mime, bytes) = tokio::task::spawn_blocking(move || -> Result<(String, Vec<u8>), TxMutationError> {
        let pc = port_db.lock().map_err(|_| TxMutationError::Internal("Portfolio DB lock poisoned".into()))?;
        transactions::get_review_snapshot(&pc, tx_id, q.page)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(map_tx_err)?;
    Ok((StatusCode::OK, [(axum::http::header::CONTENT_TYPE, mime)], bytes).into_response())
}
