use crate::cams_automation::config::CamsAutoConfig;
use crate::state::AppState;

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ForwardUploadResult {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

pub async fn forward_pdf_to_app(
    state: &AppState,
    cfg: &CamsAutoConfig,
    filename: String,
    pdf_bytes: Vec<u8>,
) -> Result<ForwardUploadResult, String> {
    let uid = cfg.vault_user.clone().ok_or("Missing vault_user for CAS import")?;
    let ingest = state.cas_ingest_provider.clone().ok_or("CasIngestProvider not configured")?;
    let st = state.clone();
    let pwd = cfg.cas_pdf_password.clone();
    let stats = tokio::task::spawn_blocking(move || {
        ingest.import_pdf_for_user(&st, &uid, &filename, &pdf_bytes, pwd.as_deref())
    })
    .await
    .map_err(|_| "CAS import worker panicked".to_string())??;

    Ok(ForwardUploadResult {
        total_parsed: stats.total_parsed,
        inserted_count: stats.inserted_count,
        skipped_duplicates: stats.skipped_duplicates,
    })
}
