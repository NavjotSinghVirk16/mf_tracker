use super::forwarder;
use super::imap_fetcher::{self, ImapSyncReport};
use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

static IMAP_SYNC_LOCK: Semaphore = Semaphore::const_new(1);

/// Spawn once in `main.rs` via: `tokio::spawn(cams_automation::start_background_poller());`
pub async fn start_background_poller() {
    let Ok(cfg) = CamsAutoConfig::from_env() else {
        tracing::error!("[cams_automation] Invalid configuration; poller not started.");
        return;
    };

    if !cfg.enabled {
        tracing::info!("[cams_automation] Disabled (set CAMS_AUTO_ENABLED=true to enable).");
        return;
    }

    let interval = Duration::from_secs(cfg.poll_interval_secs);
    tracing::info!(
        "[cams_automation] IMAP poller active (every {}s -> {})",
        cfg.poll_interval_secs,
        cfg.target_upload_url
    );

    loop {
        tokio::time::sleep(interval).await;
        if let Ok(records) = store::list_enabled_records() {
            for rec in records {
                let u_cfg = cfg.for_user_record(&rec);
                match run_imap_sync(&u_cfg).await {
                    Ok(rep) => store::record_sync_outcome(&rec.user_id, &format!("OK: {} PDF(s), {} err(s)", rep.pdfs_processed, rep.errors.len())),
                    Err(e) => store::record_sync_outcome(&rec.user_id, &format!("ERR: {e}")),
                }
            }
        }
        if !cfg.imap_username.is_empty() {
            let _ = run_imap_sync(&cfg).await;
        }
    }
}

pub async fn run_imap_sync(cfg: &CamsAutoConfig) -> Result<ImapSyncReport, String> {
    let _permit = IMAP_SYNC_LOCK
        .try_acquire()
        .map_err(|_| "IMAP sync is already in progress".to_string())?;

    let client = Arc::new(reqwest::Client::new());
    let cfg_clone = cfg.clone();

    imap_fetcher::fetch_and_process(cfg, move |filename, pdf_bytes| {
        let c = client.clone();
        let conf = cfg_clone.clone();
        async move { forwarder::forward_pdf_to_app(&c, &conf, filename, pdf_bytes).await }
    })
    .await
}
