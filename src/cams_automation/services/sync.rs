use super::forwarder;
use super::imap_fetcher::{self, ImapSyncReport};
use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store;
use crate::state::{AppState, CamsAutomationProvider, UserCasCredentials};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;

static IMAP_SYNC_LOCK: Semaphore = Semaphore::const_new(1);
static NEXT_POLL_EPOCH_SECS: AtomicU64 = AtomicU64::new(0);

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn next_poll_in_secs() -> Option<u64> {
    let target = NEXT_POLL_EPOCH_SECS.load(Ordering::Relaxed);
    if target == 0 {
        None
    } else {
        Some(target.saturating_sub(now_epoch_secs()))
    }
}

pub async fn start_background_poller(state: AppState) {
    let init_cfg = CamsAutoConfig::from_env().unwrap_or_default();
    tracing::info!("[cams_automation] Background IMAP poller active (interval={}s)", init_cfg.poll_interval_secs);
    loop {
        let cfg = CamsAutoConfig::from_env().unwrap_or_default();
        let interval = Duration::from_secs(cfg.poll_interval_secs.max(30));
        NEXT_POLL_EPOCH_SECS.store(now_epoch_secs() + interval.as_secs(), Ordering::Relaxed);
        tokio::time::sleep(interval).await;
        NEXT_POLL_EPOCH_SECS.store(0, Ordering::Relaxed);
        if !cfg.enabled { continue; }
        if let Ok(records) = store::list_enabled_records() {
            for rec in records.into_iter().filter(|r| r.enabled) {
                let u_cfg = cfg.for_user_record(&rec);
                match run_imap_sync_queued(&state, &u_cfg).await {
                    Ok(rep) => {
                        store::record_sync_outcome(&rec.user_id, &format!("Auto: {} PDF(s), {} txns ({} new), {} err(s)", rep.pdfs_processed, rep.total_parsed, rep.inserted_count, rep.errors.len()));
                        if !rep.errors.is_empty() {
                            let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cams_sync_error", "user_id": rec.user_id, "message": format!("CAMS IMAP sync warning: {}", rep.errors.join("; ")) }).to_string());
                        }
                    }
                    Err(e) => {
                        store::record_sync_outcome(&rec.user_id, &format!("ERR: {e}"));
                        let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cams_sync_error", "user_id": rec.user_id, "message": format!("CAMS IMAP sync failed: {e}") }).to_string());
                    }
                }
            }
        }
        if !cfg.imap_username.is_empty() { let _ = run_imap_sync_queued(&state, &cfg).await; }
    }
}

async fn execute_imap_sync(state: &AppState, cfg: &CamsAutoConfig) -> Result<ImapSyncReport, String> {
    let (st_clone, cfg_clone) = (state.clone(), cfg.clone());
    imap_fetcher::fetch_and_process(cfg, move |filename, pdf_bytes| {
        let (st, conf) = (st_clone.clone(), cfg_clone.clone());
        async move { forwarder::forward_pdf_to_app(&st, &conf, filename, pdf_bytes).await }
    }).await
}

pub async fn run_imap_sync(state: &AppState, cfg: &CamsAutoConfig) -> Result<ImapSyncReport, String> {
    let _permit = IMAP_SYNC_LOCK.try_acquire().map_err(|_| "IMAP sync is already in progress".to_string())?;
    execute_imap_sync(state, cfg).await
}

pub async fn run_imap_sync_queued(state: &AppState, cfg: &CamsAutoConfig) -> Result<ImapSyncReport, String> {
    let _permit = tokio::time::timeout(Duration::from_secs(60), IMAP_SYNC_LOCK.acquire())
        .await
        .map_err(|_| "Timed out waiting for active IMAP sync to finish".to_string())?
        .map_err(|_| "IMAP sync semaphore closed".to_string())?;
    execute_imap_sync(state, cfg).await
}

pub struct DirectCamsAutoProvider;

impl CamsAutomationProvider for DirectCamsAutoProvider {
    fn get_cas_credentials(&self, user_id: &str) -> Result<UserCasCredentials, String> {
        Ok(match store::get_user_record(user_id)? {
            Some(r) => UserCasCredentials { email: r.imap_username, pan: r.cams_pan, pdf_password: r.cas_pdf_password },
            None => UserCasCredentials::default(),
        })
    }

    fn sync_user_inbox(&self, state: &AppState, user_id: &str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<usize, String>> + Send>> {
        let (st, uid) = (state.clone(), user_id.to_string());
        Box::pin(async move {
            let base = CamsAutoConfig::from_env()?;
            if !base.enabled {
                return Err("CAMS automation is disabled by the server administrator (CAMS_AUTO_ENABLED=false)".to_string());
            }
            let rec = store::get_user_record(&uid)?.ok_or_else(|| "User IMAP settings not configured".to_string())?;
            let rep = run_imap_sync_queued(&st, &base.for_user_record(&rec)).await?;
            store::record_sync_outcome(&uid, &format!("Post-CAS: {} PDF(s), {} txns ({} new)", rep.pdfs_processed, rep.total_parsed, rep.inserted_count));
            Ok(rep.pdfs_processed)
        })
    }
}
