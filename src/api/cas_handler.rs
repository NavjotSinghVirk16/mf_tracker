use axum::{
    Json,
    extract::{Multipart, State},
    http::StatusCode,
};
use serde::Serialize;

use tracing::{info, warn};

use crate::api::auth_handler::{AuthenticatedUser, ErrorResponse};
use crate::repository::portfolio_repo::{self, UnreconciledHolding};
use crate::services::cas_import;
use crate::state::AppState;

#[derive(Serialize)]
pub struct CasUploadResponse {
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
    auth: AuthenticatedUser,
    mut multipart: Multipart,
) -> Result<Json<CasUploadResponse>, (StatusCode, Json<ErrorResponse>)> {
    let mut pdf_bytes: Option<Vec<u8>> = None;
    let mut pdf_password: Option<String> = None;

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
                let bytes = field.bytes().await.map_err(|e| {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(ErrorResponse {
                            error: format!("Failed reading uploaded PDF bytes: {}", e),
                        }),
                    )
                })?;
                if !bytes.is_empty() {
                    pdf_bytes = Some(bytes.to_vec());
                }
            }
            Some("password") => {
                if let Ok(pwd) = field.text().await {
                    let trimmed = pwd.trim().to_string();
                    if !trimmed.is_empty() {
                        pdf_password = Some(trimmed);
                    }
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

    let (summary, warnings) = tokio::task::spawn_blocking(move || {
        let nav_conn = state_clone.open_readonly_nav()?;
        let mut port_conn = portfolio_db
            .lock()
            .map_err(|_| "User portfolio database lock poisoned".to_string())?;

        let summary = cas_import::process_and_import_cams_pdf(
            &nav_conn,
            &mut port_conn,
            &bytes,
            pdf_password.as_deref(),
        )?;

        let mismatches = portfolio_repo::find_unreconciled_holdings(&port_conn)?;
        Ok::<_, String>((summary, mismatches))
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

    if !warnings.is_empty() {
        warn!(user_id = %auth.user_id, warning_count = warnings.len(), "CAS upload completed with unit reconciliation mismatches");
    }
    info!(
        user_id = %auth.user_id,
        total_parsed = summary.total_parsed,
        inserted = summary.inserted_count,
        skipped = summary.skipped_duplicates,
        "CAS import finished"
    );

    Ok(Json(CasUploadResponse {
        total_parsed: summary.total_parsed,
        inserted_count: summary.inserted_count,
        skipped_duplicates: summary.skipped_duplicates,
        reconciliation_warnings: warnings.into_iter().map(Into::into).collect(),
    }))
}
