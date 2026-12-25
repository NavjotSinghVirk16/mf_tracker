use axum::{
    Json,
    extract::{Multipart, Path, State},
    http::StatusCode,
};
use serde::Serialize;

use tracing::{info, warn};

use crate::auth::{AuthenticatedUser, ErrorResponse, OwnerWriteGuard, users::repository::users as auth_repo};
use crate::repository::portfolio_repo::{self, CasImportRecordDto, IdentityMismatch, UnreconciledHolding};
use crate::services::cas_import::{self, CasImportOutcome};
use crate::state::AppState;

#[derive(Serialize)]
pub struct CasUploadResponse {
    pub requires_confirmation: bool,
    pub mismatches: Vec<IdentityMismatch>,
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
    pub reconciliation_warnings: Vec<UnreconciledHoldingDto>,
}

#[derive(Serialize)]
pub struct UnreconciledHoldingDto {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub calculated_units: f64,
    pub cas_printed_balance: f64,
}

impl From<UnreconciledHolding> for UnreconciledHoldingDto {
    fn from(u: UnreconciledHolding) -> Self {
        Self {
            folio_no: u.folio_no,
            isin: u.isin,
            fund_name: u.fund_name,
            calculated_units: u.calculated_units,
            cas_printed_balance: u.cas_printed_balance,
        }
    }
}

/// `POST /api/cas/upload`
/// Expects `multipart/form-data` with:
/// - `file`: CAMS/KFintech CAS PDF file
/// - `password` (optional): PDF password (e.g., PAN + DOB)
pub async fn upload_cas_pdf(
    State(state): State<AppState>,
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
    mut multipart: Multipart,
) -> Result<Json<CasUploadResponse>, (StatusCode, Json<ErrorResponse>)> {
    let mut pdf_bytes: Option<Vec<u8>> = None;
    let mut file_name = String::from("CAS_Statement.pdf");
    let mut pdf_password: Option<String> = None;
    let mut confirm_mismatch = false;

    while let Some(field) = multipart.next_field().await.map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("Invalid multipart upload: {}", e),
            }),
        )
    })? {
        match field.name() {
            Some("file") => {
                if let Some(fname) = field.file_name().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    file_name = fname;
                }
                let bytes = field.bytes().await.map_err(|e| {
                    (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: format!("Failed reading PDF: {e}") }))
                })?;
                if !bytes.is_empty() { pdf_bytes = Some(bytes.to_vec()); }
            }
            Some("password") => {
                if let Ok(pwd) = field.text().await {
                    let trimmed = pwd.trim().to_string();
                    if !trimmed.is_empty() { pdf_password = Some(trimmed); }
                }
            }
            Some("confirm_mismatch") => {
                if let Ok(v) = field.text().await {
                    confirm_mismatch = matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes");
                }
            }
            _ => {}
        }
    }

    let bytes = pdf_bytes.ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "Missing 'file' PDF field in multipart upload".to_string(),
            }),
        )
    })?;

    let state_clone = state.clone();
    let portfolio_db = auth.portfolio_db.clone();
    let auth_db = state.auth_db.clone();
    let uid = auth.user_id.clone();

    let outcome = tokio::task::spawn_blocking(move || {
        let (p_name, p_email) = {
            let aconn = auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
            auth_repo::get_user_profile(&aconn, &uid).map(|p| (p.display_name, p.email)).unwrap_or_default()
        };
        let nav_conn = state_clone.open_readonly_nav()?;
        let mut port_conn = portfolio_db.lock().map_err(|_| "User portfolio database lock poisoned".to_string())?;
        let res = cas_import::process_and_import_cams_pdf(
            &nav_conn, &mut port_conn, &file_name, &bytes, pdf_password.as_deref(), &p_name, &p_email, confirm_mismatch,
        )?;
        match res {
            CasImportOutcome::MismatchWarning(m) => Ok::<_, String>((None, Vec::new(), m)),
            CasImportOutcome::Imported(s) => Ok((Some(s), portfolio_repo::find_unreconciled_holdings(&port_conn)?, Vec::new())),
        }
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse {
                error: "CAS import worker thread panicked".to_string(),
            }),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;

    let (summary_opt, warnings, mismatches) = outcome;
    let Some(summary) = summary_opt else {
        return Ok(Json(CasUploadResponse {
            requires_confirmation: true, mismatches, total_parsed: 0, inserted_count: 0, skipped_duplicates: 0, reconciliation_warnings: Vec::new(),
        }));
    };
    if !warnings.is_empty() {
        warn!(user_id = %auth.user_id, warning_count = warnings.len(), "CAS upload completed with unit reconciliation mismatches");
    }
    info!(user_id = %auth.user_id, inserted = summary.inserted_count, "CAS import finished");
    Ok(Json(CasUploadResponse {
        requires_confirmation: false, mismatches: Vec::new(),
        total_parsed: summary.total_parsed, inserted_count: summary.inserted_count,
        skipped_duplicates: summary.skipped_duplicates, reconciliation_warnings: warnings.into_iter().map(Into::into).collect(),
    }))
}

pub async fn list_cas_imports_handler(
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
) -> Result<Json<Vec<CasImportRecordDto>>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let items = tokio::task::spawn_blocking(move || {
        let conn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        portfolio_repo::list_cas_imports(&conn)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(items))
}

pub async fn delete_cas_import_handler(
    _guard: OwnerWriteGuard,
    auth: AuthenticatedUser,
    Path(import_id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ErrorResponse>)> {
    let port_db = auth.portfolio_db.clone();
    let (deleted, from_dt, to_dt) = tokio::task::spawn_blocking(move || {
        let mut conn = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        portfolio_repo::undo_cas_import_by_id(&mut conn, import_id)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "Worker panicked".into() })))?
    .map_err(|e| (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: e })))?;
    Ok(Json(serde_json::json!({
        "deleted_count": deleted,
        "message": format!("Removed CAS import #{} ({} → {}): deleted {} transaction(s).", import_id, from_dt, to_dt, deleted)
    })))
}
