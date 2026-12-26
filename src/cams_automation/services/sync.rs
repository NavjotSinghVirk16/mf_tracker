use super::forwarder;
use super::imap_fetcher::{self, ImapSyncReport};
use crate::cams_automation::config::CamsAutoConfig;
use crate::cams_automation::repository::store;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Semaphore, broadcast};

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

/// Spawn once in `main.rs` via: `tokio::spawn(cams_automation::start_background_poller(tx));`
pub async fn start_background_poller(events_tx: broadcast::Sender<String>) {
    let init_cfg = CamsAutoConfig::from_env().unwrap_or_default();
    tracing::info!(
        "[cams_automation] Background IMAP poller supervisor active (interval={}s)",
        init_cfg.poll_interval_secs
    );

    loop {
        let cfg = CamsAutoConfig::from_env().unwrap_or_default();
        let interval = Duration::from_secs(cfg.poll_interval_secs.max(30));
        NEXT_POLL_EPOCH_SECS.store(now_epoch_secs() + interval.as_secs(), Ordering::Relaxed);
        tokio::time::sleep(interval).await;
        NEXT_POLL_EPOCH_SECS.store(0, Ordering::Relaxed);
        if !cfg.enabled {
            continue;
        }
        if let Ok(records) = store::list_enabled_records() {
            for rec in records {
                if !rec.enabled {
                    continue;
                }
                let u_cfg = cfg.for_user_record(&rec);
                match run_imap_sync(&u_cfg).await {
                    Ok(rep) => {
                        store::record_sync_outcome(
                            &rec.user_id,
                            &format!(
                                "Auto: {} PDF(s), {} txns ({} new), {} err(s)",
                                rep.pdfs_processed,
                                rep.total_parsed,
                                rep.inserted_count,
                                rep.errors.len()
                            ),
                        );
                        if !rep.errors.is_empty() {
                            let ev = serde_json::json!({ "kind": "cams_sync_error", "user_id": rec.user_id, "message": format!("CAMS IMAP sync warning: {}", rep.errors.join("; ")) });
                            let _ = events_tx.send(ev.to_string());
                        }
                    }
                    Err(e) => {
                        store::record_sync_outcome(&rec.user_id, &format!("ERR: {e}"));
                        let ev = serde_json::json!({ "kind": "cams_sync_error", "user_id": rec.user_id, "message": format!("CAMS IMAP sync failed: {e}") });
                        let _ = events_tx.send(ev.to_string());
                    }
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
