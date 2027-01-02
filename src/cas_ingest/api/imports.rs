use crate::cas_ingest::config::CasIngestConfig;
use crate::state::{AppState, AuthenticatedUser, CasIdentityRuleDto, CasImportHistoryItem, ErrorResponse, OwnerWriteGuard, StagedCasGroupDto};
use axum::{Json, extract::{Path, Query, State}, http::StatusCode};

pub async fn list_cas_imports_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser) -> Result<Json<Vec<CasImportHistoryItem>>, (StatusCode, Json<ErrorResponse>)> {
    let ledger_prov = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let limit = CasIngestConfig::load().history_limit;
    let port_db = auth.portfolio_db.clone();
    let items = tokio::task::spawn_blocking(move || -> Result<Vec<CasImportHistoryItem>, String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger_prov.list_cas_imports(&c, limit)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(items))
}

pub async fn delete_cas_import_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Path(import_id): Path<i64>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let ledger_prov = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    let (deleted, from_dt, to_dt) = tokio::task::spawn_blocking(move || -> Result<(usize, String, String), String> {
        let mut c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger_prov.undo_cas_import(&mut c, import_id)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    let msg = format!("Removed CAS import #{import_id} ({from_dt} → {to_dt}): deleted {deleted} transaction(s).");
    let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cas_undone", "user_id": auth.user_id, "message": msg }).to_string());
    Ok(Json(serde_json::json!({ "deleted_count": deleted, "message": msg })))
}

#[derive(serde::Deserialize)]
pub struct ResolveStagedCasRequest {
    pub rule_key: String,
    pub action: String,
    #[serde(default)]
    pub remember_policy: Option<String>,
}
pub async fn list_staged_cas_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser) -> Result<Json<Vec<StagedCasGroupDto>>, (StatusCode, Json<ErrorResponse>)> {
    let ledger = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    let list = tokio::task::spawn_blocking(move || -> Result<Vec<StagedCasGroupDto>, String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger.list_staged_cas_groups(&c)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(list))
}

pub async fn resolve_staged_cas_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Json(p): Json<ResolveStagedCasRequest>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let ledger = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let hitl_lvl = state.identity_provider.as_ref().map(|id| id.get_user_hitl_level(&auth.user_id)).unwrap_or_else(|| "always".into());
    let port_db = auth.portfolio_db.clone();
    let stats_opt = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let mut c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger.resolve_staged_cas_group(&mut c, &p.rule_key, &p.action, p.remember_policy.as_deref(), &hitl_lvl)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    if let Some(s) = stats_opt {
        let cov_reqs: Vec<(String, Option<i64>, String)> = s.pending_targets.iter()
            .map(|t| (t.isin.clone(), None, t.tx_date.clone()))
            .collect();
        state.ensure_scheme_nav_coverage(cov_reqs);
        let msg = format!("Confirmed staged CAS: {} new transaction(s) added ({} duplicates skipped).", s.inserted_count, s.skipped_duplicates);
        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cas_imported", "user_id": auth.user_id, "message": msg }).to_string());
        return Ok(Json(serde_json::json!({ "inserted_count": s.inserted_count, "skipped_duplicates": s.skipped_duplicates, "pending_review_count": s.pending_review_count, "message": msg })));
    }
    Ok(Json(serde_json::json!({ "inserted_count": 0, "message": "Staged CAS batch discarded." })))
}

#[derive(serde::Deserialize)]
pub struct UpsertIdentityRuleRequest { pub rule_key: String, #[serde(default)] pub pan: String, #[serde(default)] pub investor_name: String, #[serde(default)] pub investor_email: String, pub policy: String }

pub async fn list_cas_rules_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser) -> Result<Json<Vec<CasIdentityRuleDto>>, (StatusCode, Json<ErrorResponse>)> {
    let ledger = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    let list = tokio::task::spawn_blocking(move || -> Result<Vec<CasIdentityRuleDto>, String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger.list_cas_identity_rules(&c)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(list))
}

pub async fn upsert_cas_rule_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Json(p): Json<UpsertIdentityRuleRequest>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let ledger = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger.upsert_cas_identity_rule(&c, &p.rule_key, &p.pan, &p.investor_name, &p.investor_email, &p.policy)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Trust rule updated" })))
}

#[derive(serde::Deserialize)]
pub struct DeleteRuleQuery { pub rule_key: String }

pub async fn delete_cas_rule_handler(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, Query(q): Query<DeleteRuleQuery>) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let ledger = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let port_db = auth.portfolio_db.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let c = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        ledger.delete_cas_identity_rule(&c, &q.rule_key)
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({ "message": "Trust rule deleted" })))
}
