use crate::cas_ingest::{config::CasIngestConfig, services::import_service::{self, CasImportOutcome}};
use crate::state::{AppState, AuthenticatedUser, CasIdentityMismatch, CasUnreconciledHolding, ErrorResponse, OwnerWriteGuard};
use axum::{Json, extract::{Multipart, State}, http::StatusCode};
use serde::Serialize;
use tracing::warn;

#[derive(Serialize)]
pub struct MissingHistoryNotice {
    pub folio_no: String, pub isin: String, pub fund_name: String,
    pub statement_from: String, pub opening_units: f64, pub is_gap_redemption: bool,
}

#[derive(Serialize)]
pub struct CasUploadResponse {
    pub requires_confirmation: bool,
    pub auto_rejected_investor: Option<String>,
    pub staged_group: Option<crate::state::StagedCasGroupDto>,
    pub mismatches: Vec<CasIdentityMismatch>,
    pub total_parsed: usize, pub inserted_count: usize, pub skipped_duplicates: usize,
    pub pending_review_count: usize,
    pub missing_history: Vec<MissingHistoryNotice>,
    pub parse_warnings: Vec<String>,
    pub reconciliation_warnings: Vec<CasUnreconciledHolding>,
}


pub async fn upload_cas_pdf(State(state): State<AppState>, _g: OwnerWriteGuard, auth: AuthenticatedUser, mut multipart: Multipart) -> Result<Json<CasUploadResponse>, (StatusCode, Json<ErrorResponse>)> {
    let (mut pdf_bytes, mut file_name, mut pdf_password, mut confirm_mismatch) = (None, String::from("CAS_Statement.pdf"), None, false);
    while let Some(field) = multipart.next_field().await.map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: format!("Invalid multipart upload: {e}") })))? {
        match field.name() {
            Some("file") => {
                if let Some(fnm) = field.file_name().map(str::trim).filter(|s| !s.is_empty()) { file_name = fnm.to_string(); }
                let bytes = field.bytes().await.map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: format!("Failed reading PDF: {e}") })))?;
                if !bytes.is_empty() { pdf_bytes = Some(bytes.to_vec()); }
            }
            Some("password") => { if let Ok(p) = field.text().await { let t = p.trim().to_string(); if !t.is_empty() { pdf_password = Some(t); } } }
            Some("confirm_mismatch") => { if let Ok(v) = field.text().await { confirm_mismatch = matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes"); } }
            _ => {}
        }
    }
    let bytes = pdf_bytes.ok_or_else(|| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "Missing 'file' PDF field".into() })))?;
    let nav_prov = state.nav_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "NavProvider missing".into() })))?;
    let ledger_prov = state.portfolio_ledger_provider.clone().ok_or_else(|| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "PortfolioLedgerProvider missing".into() })))?;
    let id_prov = state.identity_provider.clone();
    let tol = CasIngestConfig::load().reconciliation_tolerance;
    let (port_db, uid) = (auth.portfolio_db.clone(), auth.user_id.clone());
    let (rep_opt, unrec, staged_opt, rejected_who) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let (p_name, p_email) = id_prov.as_ref().map(|p| p.get_user_contact(&uid)).unwrap_or_default();
        let hitl_lvl = id_prov.as_ref().map(|p| p.get_user_hitl_level(&uid)).unwrap_or_else(|| "always".into());
        let mut port_conn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        match import_service::process_and_import_cams_pdf(nav_prov.as_ref(), ledger_prov.as_ref(), &mut port_conn, &file_name, &bytes, pdf_password.as_deref(), &p_name, &p_email, confirm_mismatch, &hitl_lvl)? {
            CasImportOutcome::Staged(grp) => Ok((None, Vec::new(), Some(grp), None)),
            CasImportOutcome::AutoRejected(who) => Ok((None, Vec::new(), None, Some(who))),
            CasImportOutcome::Imported(rep) => Ok((Some(rep), ledger_prov.find_unreconciled_holdings(&port_conn, tol)?, None, None)),
        }
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "CAS worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    if let Some(who) = rejected_who {
        return Ok(Json(CasUploadResponse { requires_confirmation: false, auto_rejected_investor: Some(who), staged_group: None, mismatches: Vec::new(), total_parsed: 0, inserted_count: 0, skipped_duplicates: 0, pending_review_count: 0, missing_history: Vec::new(), parse_warnings: Vec::new(), reconciliation_warnings: Vec::new() }));
    }
    let Some(rep) = rep_opt else {
        let mis = staged_opt.as_ref().map(|g| g.mismatches.clone()).unwrap_or_default();
        let cnt = staged_opt.as_ref().map(|g| g.staged_tx_count).unwrap_or(0);
        return Ok(Json(CasUploadResponse { requires_confirmation: true, auto_rejected_investor: None, staged_group: staged_opt, mismatches: mis, total_parsed: cnt, inserted_count: 0, skipped_duplicates: 0, pending_review_count: 0, missing_history: Vec::new(), parse_warnings: Vec::new(), reconciliation_warnings: Vec::new() }));
    };
    let mut missing_history: Vec<MissingHistoryNotice> = rep.scheme_meta.iter()
        .filter(|s| s.pdf_math_ok && s.open_units > tol)
        .map(|s| MissingHistoryNotice { folio_no: s.folio_no.clone(), isin: s.isin.clone(), fund_name: s.fund_name.clone(), statement_from: rep.statement_from.clone(), opening_units: s.open_units, is_gap_redemption: false })
        .collect();
    let mut true_warnings = Vec::new();
    for w in unrec {
        if let Some(m) = missing_history.iter_mut().find(|x| x.folio_no.trim() == w.folio_no.trim() && x.isin == w.isin) {
            m.is_gap_redemption = true;
        } else {
            true_warnings.push(w);
        }
    }
    let coverage_reqs: Vec<(String, Option<i64>, String)> = rep.scheme_meta.iter()
        .map(|s| (s.isin.clone(), s.scheme_code, rep.statement_from.clone()))
        .collect();
    state.ensure_scheme_nav_coverage(coverage_reqs);
    let summary = rep.summary;
    if !true_warnings.is_empty() { warn!(user_id = %auth.user_id, count = true_warnings.len(), "CAS reconciliation warnings"); }
    if summary.inserted_count > 0 {
        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cas_imported", "user_id": auth.user_id, "message": format!("CAS imported: {} new transaction(s) added", summary.inserted_count) }).to_string());
    }
    Ok(Json(CasUploadResponse { requires_confirmation: false, auto_rejected_investor: None, staged_group: None, mismatches: Vec::new(), total_parsed: summary.total_parsed, inserted_count: summary.inserted_count, skipped_duplicates: summary.skipped_duplicates, pending_review_count: summary.pending_review_count, missing_history, parse_warnings: rep.parse_warnings, reconciliation_warnings: true_warnings }))
}
