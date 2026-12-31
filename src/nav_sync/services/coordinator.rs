use super::{fetcher::{build_amfi_history_url, fetch_amfi_with_retry}, parser::parse_amfi_text_with_ceiling};
use crate::nav_sync::{config::NavSyncConfig, repository::nav_repo::{self, LifecycleTransitionStats, NavRecord, SchemeRecord, UpsertCounts}};
use chrono::NaiveDate;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Semaphore, broadcast};
use tokio::time::sleep;
use tracing::{debug, info, trace, warn};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct BackfillRequest { pub from_date: Option<String>, pub to_date: Option<String>, pub exact_date: Option<String> }

#[derive(Debug, Clone, Serialize)]
pub struct BackfillSummary {
    pub trigger: String, pub status: String, pub from_date: String, pub to_date: String,
    pub rows_parsed: usize, pub rows_inserted: usize, pub rows_updated: usize,
    pub reactivated_schemes: usize, pub closed_schemes: usize, pub message: String,
}

pub type PostSyncHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct SyncCoordinator {
    pub nav_db: Arc<Mutex<Connection>>,
    pub lock: Arc<Semaphore>,
    pub events_tx: Option<broadcast::Sender<String>>,
    pub post_sync_hook: Option<PostSyncHook>,
}
impl SyncCoordinator {
    pub fn new(nav_db: Arc<Mutex<Connection>>) -> Self { Self { nav_db, lock: Arc::new(Semaphore::new(1)), events_tx: None, post_sync_hook: None } }
    pub fn new_with_events(nav_db: Arc<Mutex<Connection>>, tx: broadcast::Sender<String>) -> Self { Self { nav_db, lock: Arc::new(Semaphore::new(1)), events_tx: Some(tx), post_sync_hook: None } }
    pub fn set_post_sync_hook(&mut self, hook: PostSyncHook) { self.post_sync_hook = Some(hook); }
    pub fn today_ist() -> NaiveDate { crate::utils::today_configured_tz() }

    pub async fn refresh_lifecycle(&self) -> Result<LifecycleTransitionStats, String> {
        let (nav_db, today) = (self.nav_db.clone(), Self::today_ist());
        tokio::task::spawn_blocking(move || -> Result<LifecycleTransitionStats, String> {
            let mut n = nav_db.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
            nav_repo::refresh_scheme_lifecycle_statuses(&mut n, today).map_err(|e| e.to_string())
        }).await.map_err(|_| "Lifecycle worker panicked".to_string())?
    }

    pub async fn run_auto_sync(&self, trigger: &str) -> Result<BackfillSummary, String> {
        let _permit = self.lock.try_acquire().map_err(|_| "An AMFI sync or backfill job is already running".to_string())?;
        self.execute_two_phase_auto_sync(trigger).await
    }

    async fn execute_two_phase_auto_sync(&self, trigger: &str) -> Result<BackfillSummary, String> {
        let cfg = NavSyncConfig::load();
        let today = Self::today_ist();
        let rolling_start = today - chrono::Duration::days(cfg.rolling_window_days);
        let db_check = self.nav_db.clone();
        let has_any_navs = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let c = db_check.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
            Ok(c.query_row("SELECT COUNT(*) FROM nav_history LIMIT 1", [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())? > 0)
        }).await.map_err(|e| e.to_string())??;

        let phase1_start = if has_any_navs { rolling_start } else { NaiveDate::parse_from_str(&cfg.default_seed_date, "%Y-%m-%d").unwrap_or(rolling_start) };
        let mut summary = self.execute_range_sync(trigger, phase1_start, today, true).await?;
        if has_any_navs {
            let db_gap = self.nav_db.clone();
            let oldest = tokio::task::spawn_blocking(move || -> Result<Option<NaiveDate>, String> {
                let c = db_gap.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
                nav_repo::get_oldest_active_scheme_max_date(&c).map_err(|e| e.to_string())
            }).await.map_err(|e| e.to_string())??;
            if let Some(max_d) = oldest {
                let (gap_start, gap_end) = (max_d + chrono::Duration::days(1), rolling_start - chrono::Duration::days(1));
                if gap_start <= gap_end {
                    info!(%gap_start, %gap_end, "Phase 2 per-fund gap detected; backfilling");
                    let gap = self.execute_range_sync(&format!("{trigger}_gap_backfill"), gap_start, gap_end, false).await?;
                    summary.from_date = gap.from_date; summary.rows_parsed += gap.rows_parsed;
                    summary.rows_inserted += gap.rows_inserted; summary.rows_updated += gap.rows_updated;
                    summary.message = format!("[{trigger}] Synced {} -> {}: parsed={}, inserted={}, updated={}, reactivated={}, closed={}", summary.from_date, summary.to_date, summary.rows_parsed, summary.rows_inserted, summary.rows_updated, summary.reactivated_schemes, summary.closed_schemes);
                }
            }
        }
        Ok(summary)
    }
    pub async fn run_manual_backfill(&self, req: BackfillRequest) -> Result<BackfillSummary, String> {
        let _permit = self.lock.try_acquire().map_err(|_| "An AMFI sync or backfill job is already running".to_string())?;
        let cfg = NavSyncConfig::load();
        let today = Self::today_ist();
        if let Some(exact_str) = req.exact_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let target = NaiveDate::parse_from_str(exact_str, "%Y-%m-%d").map_err(|_| "Invalid exact_date format".to_string())?;
            if target > today + chrono::Duration::days(1) { return Err(format!("exact_date ({target}) cannot be in the future")); }
            return self.execute_range_sync("manual_exact_date", target, target, false).await;
        }
        if let Some(from_str) = req.from_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let start = NaiveDate::parse_from_str(from_str, "%Y-%m-%d").map_err(|_| "Invalid from_date format".to_string())?;
            let end = match req.to_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(to_s) => NaiveDate::parse_from_str(to_s, "%Y-%m-%d").map_err(|_| "Invalid to_date format".to_string())?,
                None => today,
            };
            if start > end { return Err(format!("from_date ({start}) cannot be after to_date ({end})")); }
            if end > today + chrono::Duration::days(1) { return Err(format!("to_date ({end}) cannot be in the future")); }
            let allow_life = (end - start).num_days() >= cfg.rolling_window_days && end >= today - chrono::Duration::days(2);
            return self.execute_range_sync("manual_range", start, end, allow_life).await;
        }
        self.execute_two_phase_auto_sync("manual_auto_sweep").await
    }

    async fn execute_range_sync(&self, trigger: &str, start_date: NaiveDate, end_date: NaiveDate, update_lifecycle: bool) -> Result<BackfillSummary, String> {
        let (from_iso, to_iso) = (start_date.format("%Y-%m-%d").to_string(), end_date.format("%Y-%m-%d").to_string());
        let (db_start, trig_owned, fc, tc) = (self.nav_db.clone(), trigger.to_string(), from_iso.clone(), to_iso.clone());
        let run_id = tokio::task::spawn_blocking(move || -> Result<i64, String> {
            let c = db_start.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
            nav_repo::start_sync_run(&c, &trig_owned, Some(&fc), Some(&tc)).map_err(|e| e.to_string())
        }).await.map_err(|e| e.to_string())??;

        match self.fetch_chunks_and_commit(start_date, end_date, update_lifecycle).await {
            Ok((total_parsed, counts, lifecycle)) => {
                let (db_fin, fi, ti) = (self.nav_db.clone(), from_iso.clone(), to_iso.clone());
                let _ = tokio::task::spawn_blocking(move || { if let Ok(c) = db_fin.lock() { let _ = nav_repo::finish_sync_run(&c, run_id, Some(&fi), Some(&ti), total_parsed, counts, None); } }).await;
                if counts.inserted > 0
                    && let Some(hook) = self.post_sync_hook.clone()
                {
                    let _ = tokio::task::spawn_blocking(move || hook()).await;
                }
                let msg = format!("[{trigger}] Synced {from_iso} -> {to_iso}: parsed={total_parsed}, inserted={}, updated={}, reactivated={}, closed={}", counts.inserted, counts.updated, lifecycle.reactivated_count, lifecycle.closed_count);
                if let Some(tx) = &self.events_tx {
                    let toast = if counts.inserted + counts.updated > 0 {
                        format!("AMFI NAVs updated (+{} new, ~{} revised)", counts.inserted, counts.updated)
                    } else {
                        String::new()
                    };
                    let ev = serde_json::json!({ "kind": "nav_updated", "to_date": to_iso, "message": toast });
                    let _ = tx.send(ev.to_string());
                }
                Ok(BackfillSummary { trigger: trigger.into(), status: "success".into(), from_date: from_iso, to_date: to_iso, rows_parsed: total_parsed, rows_inserted: counts.inserted, rows_updated: counts.updated, reactivated_schemes: lifecycle.reactivated_count, closed_schemes: lifecycle.closed_count, message: msg })
            }
            Err(err_msg) => {
                let (db_fail, fi, ti, ec) = (self.nav_db.clone(), from_iso, to_iso, err_msg.clone());
                let _ = tokio::task::spawn_blocking(move || { if let Ok(c) = db_fail.lock() { let _ = nav_repo::finish_sync_run(&c, run_id, Some(&fi), Some(&ti), 0, UpsertCounts::default(), Some(&ec)); } }).await;
                Err(err_msg)
            }
        }
    }
    async fn fetch_chunks_and_commit(&self, start_date: NaiveDate, end_date: NaiveDate, update_lifecycle: bool) -> Result<(usize, UpsertCounts, LifecycleTransitionStats), String> {
        let cfg = NavSyncConfig::load();
        let client = reqwest::Client::builder().timeout(Duration::from_secs(cfg.http_timeout_secs)).user_agent(&cfg.user_agent).build().map_err(|e| e.to_string())?;
        let (mut chunk_start, mut total_parsed, mut total_counts) = (start_date, 0usize, UpsertCounts::default());

        while chunk_start <= end_date {
            let chunk_end = (chunk_start + chrono::Duration::days(cfg.rolling_window_days)).min(end_date);
            let (frm, to) = (chunk_start.format("%d-%b-%Y").to_string(), chunk_end.format("%d-%b-%Y").to_string());
            let (mut chunk_schemes, mut chunk_navs): (Vec<SchemeRecord>, Vec<NavRecord>) = (Vec::new(), Vec::new());

            for &scheme_type in &cfg.scheme_types {
                let url = build_amfi_history_url(scheme_type, &frm, &to);
                debug!(scheme_type, %frm, %to, "Fetching AMFI NAV chunk");
                let body = fetch_amfi_with_retry(&client, &url, cfg.max_retries).await?;
                if !body.is_empty() {
                    let (mut s_rows, mut n_rows) = parse_amfi_text_with_ceiling(&body, end_date)?;
                    trace!(scheme_type, schemes = s_rows.len(), navs = n_rows.len(), "Parsed AMFI chunk");
                    chunk_schemes.append(&mut s_rows); chunk_navs.append(&mut n_rows);
                }
                sleep(Duration::from_millis(cfg.chunk_delay_ms)).await;
            }
            total_parsed += chunk_navs.len();
            if !chunk_navs.is_empty() {
                let db_clone = self.nav_db.clone();
                let batch = tokio::task::spawn_blocking(move || -> Result<UpsertCounts, String> {
                    let mut c = db_clone.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
                    nav_repo::upsert_nav_batch(&mut c, &chunk_schemes, &chunk_navs).map_err(|e| e.to_string())
                }).await.map_err(|e| e.to_string())??;
                total_counts.inserted += batch.inserted; total_counts.updated += batch.updated;
            }
            info!(%frm, %to, total_parsed, inserted = total_counts.inserted, updated = total_counts.updated, "AMFI chunk committed");
            chunk_start = chunk_end + chrono::Duration::days(1);
        }

        let mut lifecycle = LifecycleTransitionStats::default();
        if update_lifecycle {
            if total_parsed < cfg.min_rows_for_lifecycle_update {
                warn!(total_parsed, threshold = cfg.min_rows_for_lifecycle_update, "Skipping lifecycle update due to low row count");
            } else {
                let db_life = self.nav_db.clone();
                lifecycle = tokio::task::spawn_blocking(move || -> Result<LifecycleTransitionStats, String> {
                    let mut c = db_life.lock().map_err(|_| "AMFI NAV DB lock poisoned".to_string())?;
                    nav_repo::refresh_scheme_lifecycle_statuses(&mut c, end_date).map_err(|e| e.to_string())
                }).await.map_err(|e| e.to_string())??;
            }
        }
        Ok((total_parsed, total_counts, lifecycle))
    }
}
