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
    let is_zk = state.identity_provider.as_deref().map(|id| id.is_zero_knowledge_user(&uid)).unwrap_or(false);
    let active_vault = state.unlocked_session_vaults().into_iter().find(|(u, _)| u == &uid).map(|(_, db)| db);
    if is_zk && active_vault.is_none() {
        let fname_c = filename.clone();
        crate::cams_automation::repository::store::enqueue_staged_cas_pdf(&uid, &fname_c, &pdf_bytes)?;
        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cas_staged", "user_id": uid, "message": format!("Encrypted CAS '{filename}' queued in Zero-Knowledge staging; will import on next login.") }).to_string());
        return Ok(ForwardUploadResult { total_parsed: 0, inserted_count: 0, skipped_duplicates: 0 });
    }
    let ingest = state.cas_ingest_provider.clone().ok_or("CasIngestProvider not configured")?;
    let st = state.clone();
    let pwd = cfg.cas_pdf_password.clone();
    let stats = tokio::task::spawn_blocking(move || {
        if let Some(db_arc) = active_vault {
            let mut conn = db_arc.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
            ingest.import_pdf_into_unlocked_vault(&st, &uid, &mut conn, &filename, &pdf_bytes, pwd.as_deref())
        } else {
            ingest.import_pdf_for_user(&st, &uid, &filename, &pdf_bytes, pwd.as_deref())
        }
    })
    .await
    .map_err(|_| "CAS import worker panicked".to_string())??;

    Ok(ForwardUploadResult {
        total_parsed: stats.total_parsed,
        inserted_count: stats.inserted_count,
        skipped_duplicates: stats.skipped_duplicates,
    })
}
