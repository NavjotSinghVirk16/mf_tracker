use crate::auth::{AuthenticatedUser, ErrorResponse, OwnerWriteGuard};
use crate::cas_ingest::{repository::cas_store::{self, IdentityMismatch, UnreconciledHolding}, services::import_service::{self, CasImportOutcome}};
use crate::state::AppState;
use axum::{Json, extract::{Multipart, State}, http::StatusCode};
use serde::Serialize;
use tracing::{info, warn};

#[derive(Serialize)]
pub struct CasUploadResponse {
    pub requires_confirmation: bool, pub mismatches: Vec<IdentityMismatch>,
    pub total_parsed: usize, pub inserted_count: usize, pub skipped_duplicates: usize,
    pub reconciliation_warnings: Vec<UnreconciledHolding>,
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
    let (st, port_db, auth_db, uid) = (state.clone(), auth.portfolio_db.clone(), state.auth_db.clone(), auth.user_id.clone());
    let (summary_opt, warnings, mismatches) = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let (p_name, p_email) = aconn_profile(&auth_db, &uid);
        let nav_conn = st.open_readonly_nav()?;
        let mut port_conn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        match import_service::process_and_import_cams_pdf(&nav_conn, &mut port_conn, &file_name, &bytes, pdf_password.as_deref(), &p_name, &p_email, confirm_mismatch)? {
            CasImportOutcome::MismatchWarning(m) => Ok((None, Vec::new(), m)),
            CasImportOutcome::Imported(s) => Ok((Some(s), cas_store::find_unreconciled_holdings(&port_conn)?, Vec::new())),
        }
    }).await.map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "CAS worker panicked".into() })))?
      .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    let Some(summary) = summary_opt else {
        return Ok(Json(CasUploadResponse { requires_confirmation: true, mismatches, total_parsed: 0, inserted_count: 0, skipped_duplicates: 0, reconciliation_warnings: Vec::new() }));
    };
    if !warnings.is_empty() { warn!(user_id = %auth.user_id, count = warnings.len(), "CAS reconciliation warnings"); }
    info!(user_id = %auth.user_id, inserted = summary.inserted_count, "CAS import finished");
    if summary.inserted_count > 0 {
        let ev = serde_json::json!({
            "kind": "cas_imported",
            "user_id": auth.user_id,
            "message": format!("CAS imported: {} new transaction(s) added", summary.inserted_count)
        });
        let _ = state.nav_events_tx.send(ev.to_string());
    }
    Ok(Json(CasUploadResponse { requires_confirmation: false, mismatches: Vec::new(), total_parsed: summary.total_parsed, inserted_count: summary.inserted_count, skipped_duplicates: summary.skipped_duplicates, reconciliation_warnings: warnings }))
}

fn aconn_profile(auth_db: &std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>, uid: &str) -> (String, String) {
    auth_db.lock().ok().and_then(|c| c.query_row("SELECT display_name, email FROM users WHERE user_id = ?1", [uid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).ok()).unwrap_or_default()
}
