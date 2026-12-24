use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, broadcast};
use tokio::time::sleep;
use tracing::{debug, error, info, trace, warn};

use crate::repository::nav_repo::{
    self, LifecycleTransitionStats, NavRecord, SchemeRecord, UpsertCounts,
};

/// Safe single-request window below AMFI's 90-day historical query ceiling.
pub const ROLLING_WINDOW_DAYS: i64 = 85;

/// Seed date used when `nav_history` is completely empty on a fresh installation.
pub const DEFAULT_SEED_DATE: &str = "2006-04-01";

/// Minimum valid NAV rows required from a full 85-day sweep across all scheme types
/// before allowing scheme lifecycle status (`closed`) transitions to run.
const MIN_ROWS_FOR_LIFECYCLE_UPDATE: usize = 10_000;

/// Request payload for `POST /api/sync/backfill`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct BackfillRequest {
    /// Optional start date (`YYYY-MM-DD`).
    pub from_date: Option<String>,
    /// Optional end date (`YYYY-MM-DD`). Defaults to today (IST) when `from_date` is set.
    pub to_date: Option<String>,
    /// Convenience field to backfill one specific date (`YYYY-MM-DD`).
    pub exact_date: Option<String>,
}

/// Response summary returned by automated and manual sync/backfill runs.
#[derive(Debug, Clone, Serialize)]
pub struct BackfillSummary {
    pub trigger: String,
    pub status: String,
    pub from_date: String,
    pub to_date: String,
    pub rows_parsed: usize,
    pub rows_inserted: usize,
    pub rows_updated: usize,
    pub reactivated_schemes: usize,
    pub closed_schemes: usize,
    pub message: String,
}

/// Shared coordinator guarding AMFI sync & backfill operations with `Semaphore(1)`
/// so startup, scheduled IST runs, and manual API triggers never overlap.
#[derive(Clone)]
pub struct SyncCoordinator {
    pub nav_db: Arc<Mutex<Connection>>,
    pub lock: Arc<Semaphore>,
    pub events_tx: Option<broadcast::Sender<String>>,
}

impl SyncCoordinator {
    pub fn new(nav_db: Arc<Mutex<Connection>>) -> Self {
        Self { nav_db, lock: Arc::new(Semaphore::new(1)), events_tx: None }
    }

    pub fn new_with_events(nav_db: Arc<Mutex<Connection>>, tx: broadcast::Sender<String>) -> Self {
        Self { nav_db, lock: Arc::new(Semaphore::new(1)), events_tx: Some(tx) }
    }

    /// Returns current date in `Asia/Kolkata` regardless of container OS `TZ` settings.
    pub fn today_ist() -> NaiveDate {
        Utc::now().with_timezone(&Kolkata).date_naive()
    }

    /// Runs the two-phase automated sync:
    ///
    /// **Phase 1 (Always First — Rolling 85-day sweep + 100-day lifecycle classification):**
    /// - If `nav_history` is completely empty, seeds from `DEFAULT_SEED_DATE` (`2015-01-01`) -> `today_ist`.
    /// - Otherwise, always sweeps `today_ist - 85 days` -> `today_ist` first and runs the
    ///   100-day scheme lifecycle update (`active`, `closed`, `reactivated`) so defunct historical
    ///   schemes are marked `closed` before checking for per-fund gaps.
    ///
    /// **Phase 2 (Per-fund historical gap backfill):**
    /// - Queries `MIN(MAX(nav_date))` across remaining `active` / `reactivated` schemes.
    /// - If any active scheme is still missing data older than `today_ist - 85 days` (e.g. after
    ///   a multi-month outage), backfills `oldest_active_max + 1 day` -> `today_ist - 86 days`.
    pub async fn run_auto_sync(&self, trigger: &str) -> Result<BackfillSummary, String> {
        let _permit = self
            .lock
            .try_acquire()
            .map_err(|_| "An AMFI sync or backfill job is already running".to_string())?;

        self.execute_two_phase_auto_sync(trigger).await
    }

    async fn execute_two_phase_auto_sync(&self, trigger: &str) -> Result<BackfillSummary, String> {
        let today = Self::today_ist();
        let rolling_start = today - chrono::Duration::days(ROLLING_WINDOW_DAYS);

        let db_check = self.nav_db.clone();
        let has_any_navs = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let conn = db_check
                .lock()
                .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM nav_history LIMIT 1", [], |r| r.get(0))
                .map_err(|e| format!("Failed checking nav_history: {}", e))?;
            Ok(count > 0)
        })
        .await
        .map_err(|e| format!("Blocking task join error: {}", e))??;

        let phase1_start = if has_any_navs {
            rolling_start
        } else {
            NaiveDate::parse_from_str(DEFAULT_SEED_DATE, "%Y-%m-%d").unwrap_or(rolling_start)
        };

        // Phase 1: Sweep recent 85 days (or full seed on empty DB) and classify 100-day lifecycle
        let mut summary = self
            .execute_range_sync(trigger, phase1_start, today, true)
            .await?;

        // Phase 2: Check if any genuinely active scheme still has a gap older than `rolling_start`
        if has_any_navs {
            let db_gap = self.nav_db.clone();
            let oldest_active =
                tokio::task::spawn_blocking(move || -> Result<Option<NaiveDate>, String> {
                    let conn = db_gap
                        .lock()
                        .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                    nav_repo::get_oldest_active_scheme_max_date(&conn)
                        .map_err(|e| format!("Failed querying per-fund max NAV date: {}", e))
                })
                .await
                .map_err(|e| format!("Blocking task join error: {}", e))??;

            if let Some(max_d) = oldest_active {
                let gap_start = max_d + chrono::Duration::days(1);
                let gap_end = rolling_start - chrono::Duration::days(1);
                if gap_start <= gap_end {
                    info!(
                        %gap_start,
                        %gap_end,
                        "Phase 2 per-fund gap detected; backfilling active scheme history"
                    );
                    let gap_trigger = format!("{}_gap_backfill", trigger);
                    let gap_summary = self
                        .execute_range_sync(&gap_trigger, gap_start, gap_end, false)
                        .await?;

                    summary.from_date = gap_summary.from_date;
                    summary.rows_parsed += gap_summary.rows_parsed;
                    summary.rows_inserted += gap_summary.rows_inserted;
                    summary.rows_updated += gap_summary.rows_updated;
                    summary.message = format!(
                        "[{}] Synced {} -> {}: parsed={}, inserted={}, updated={}, reactivated={}, closed={}",
                        trigger,
                        summary.from_date,
                        summary.to_date,
                        summary.rows_parsed,
                        summary.rows_inserted,
                        summary.rows_updated,
                        summary.reactivated_schemes,
                        summary.closed_schemes
                    );
                }
            }
        }

        Ok(summary)
    }

    /// Executes a manual or date-specific backfill request:
    /// - `exact_date`: fetches only that single date (does not mark missing schemes `closed`).
    /// - `from_date` (+ optional `to_date`): fetches the custom range in 85-day chunks.
    /// - Empty payload `{}`: runs the two-phase auto-sweep on demand.
    pub async fn run_manual_backfill(
        &self,
        req: BackfillRequest,
    ) -> Result<BackfillSummary, String> {
        let _permit = self
            .lock
            .try_acquire()
            .map_err(|_| "An AMFI sync or backfill job is already running".to_string())?;

        let today = Self::today_ist();

        // Mode 1: Single exact date
        if let Some(exact_str) = req
            .exact_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let target = NaiveDate::parse_from_str(exact_str, "%Y-%m-%d")
                .map_err(|_| "Invalid exact_date format; expected YYYY-MM-DD".to_string())?;
            if target > today + chrono::Duration::days(1) {
                return Err(format!("exact_date ({}) cannot be in the future", target));
            }
            return self
                .execute_range_sync("manual_exact_date", target, target, false)
                .await;
        }

        // Mode 2: Custom date range
        if let Some(from_str) = req
            .from_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let start = NaiveDate::parse_from_str(from_str, "%Y-%m-%d")
                .map_err(|_| "Invalid from_date format; expected YYYY-MM-DD".to_string())?;
            let end = match req
                .to_date
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(to_s) => NaiveDate::parse_from_str(to_s, "%Y-%m-%d")
                    .map_err(|_| "Invalid to_date format; expected YYYY-MM-DD".to_string())?,
                None => today,
            };

            if start > end {
                return Err(format!(
                    "from_date ({}) cannot be after to_date ({})",
                    start, end
                ));
            }
            if end > today + chrono::Duration::days(1) {
                return Err(format!("to_date ({}) cannot be in the future", end));
            }

            let span_days = (end - start).num_days();
            let allow_lifecycle =
                span_days >= ROLLING_WINDOW_DAYS && end >= today - chrono::Duration::days(2);
            return self
                .execute_range_sync("manual_range", start, end, allow_lifecycle)
                .await;
        }

        // Mode 3: Manual full two-phase auto-sweep
        self.execute_two_phase_auto_sync("manual_auto_sweep").await
    }

    async fn execute_range_sync(
        &self,
        trigger: &str,
        start_date: NaiveDate,
        end_date: NaiveDate,
        update_lifecycle: bool,
    ) -> Result<BackfillSummary, String> {
        let from_iso = start_date.format("%Y-%m-%d").to_string();
        let to_iso = end_date.format("%Y-%m-%d").to_string();

        // Record start in `sync_runs`
        let db_start = self.nav_db.clone();
        let trig_owned = trigger.to_string();
        let from_clone = from_iso.clone();
        let to_clone = to_iso.clone();
        let run_id = tokio::task::spawn_blocking(move || -> Result<i64, String> {
            let conn = db_start
                .lock()
                .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
            nav_repo::start_sync_run(&conn, &trig_owned, Some(&from_clone), Some(&to_clone))
                .map_err(|e| format!("Failed recording sync_runs start: {}", e))
        })
        .await
        .map_err(|e| format!("Blocking task join error: {}", e))??;

        let result = self
            .fetch_chunks_and_commit(start_date, end_date, update_lifecycle)
            .await;

        match result {
            Ok((total_parsed, counts, lifecycle)) => {
                let db_finish = self.nav_db.clone();
                let f_iso = from_iso.clone();
                let t_iso = to_iso.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(conn) = db_finish.lock() {
                        let _ = nav_repo::finish_sync_run(
                            &conn,
                            run_id,
                            Some(&f_iso),
                            Some(&t_iso),
                            total_parsed,
                            counts,
                            None,
                        );
                    }
                })
                .await;

                let msg = format!(
                    "[{}] Synced {} -> {}: parsed={}, inserted={}, updated={}, reactivated={}, closed={}",
                    trigger,
                    from_iso,
                    to_iso,
                    total_parsed,
                    counts.inserted,
                    counts.updated,
                    lifecycle.reactivated_count,
                    lifecycle.closed_count
                );

                if let Some(tx) = &self.events_tx {
                    let _ = tx.send(format!("nav_updated:{}", to_iso));
                }

                Ok(BackfillSummary {
                    trigger: trigger.to_string(),
                    status: "success".to_string(),
                    from_date: from_iso,
                    to_date: to_iso,
                    rows_parsed: total_parsed,
                    rows_inserted: counts.inserted,
                    rows_updated: counts.updated,
                    reactivated_schemes: lifecycle.reactivated_count,
                    closed_schemes: lifecycle.closed_count,
                    message: msg,
                })
            }
            Err(err_msg) => {
                let db_fail = self.nav_db.clone();
                let f_iso = from_iso.clone();
                let t_iso = to_iso.clone();
                let err_copy = err_msg.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(conn) = db_fail.lock() {
                        let _ = nav_repo::finish_sync_run(
                            &conn,
                            run_id,
                            Some(&f_iso),
                            Some(&t_iso),
                            0,
                            UpsertCounts::default(),
                            Some(&err_copy),
                        );
                    }
                })
                .await;

                Err(err_msg)
            }
        }
    }

    async fn fetch_chunks_and_commit(
        &self,
        start_date: NaiveDate,
        end_date: NaiveDate,
        update_lifecycle: bool,
    ) -> Result<(usize, UpsertCounts, LifecycleTransitionStats), String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .user_agent("Mozilla/5.0 (compatible; mf_tracker/1.0)")
            .build()
            .map_err(|e| format!("Failed building HTTP client: {}", e))?;

        let mut chunk_start = start_date;
        let mut total_parsed = 0usize;
        let mut total_counts = UpsertCounts::default();

        while chunk_start <= end_date {
            let chunk_end =
                (chunk_start + chrono::Duration::days(ROLLING_WINDOW_DAYS)).min(end_date);
            let frm = chunk_start.format("%d-%b-%Y").to_string();
            let to = chunk_end.format("%d-%b-%Y").to_string();

            let mut chunk_schemes: Vec<SchemeRecord> = Vec::new();
            let mut chunk_navs: Vec<NavRecord> = Vec::new();

            // Query all 3 AMFI scheme categories: tp=1 (Open Ended), tp=2 (Close Ended), tp=3 (Interval)
            for scheme_type in [1, 2, 3] {
                let url = format!(
                    "https://portal.amfiindia.com/DownloadNAVHistoryReport_Po.aspx?tp={}&frmdt={}&todt={}",
                    scheme_type, frm, to
                );
                debug!(scheme_type, %frm, %to, "Fetching AMFI NAV chunk");

                let body = fetch_amfi_with_retry(&client, &url, 4).await?;
                if !body.is_empty() {
                    let (mut s_rows, mut n_rows) = parse_amfi_text_with_ceiling(&body, end_date)?;
                    trace!(scheme_type, schemes = s_rows.len(), navs = n_rows.len(), "Parsed AMFI chunk rows");
                    chunk_schemes.append(&mut s_rows);
                    chunk_navs.append(&mut n_rows);
                } else {
                    trace!(scheme_type, %frm, %to, "No AMFI data returned for scheme type in window");
                }

                sleep(Duration::from_millis(500)).await;
            }

            total_parsed += chunk_navs.len();

            if !chunk_navs.is_empty() {
                let db_clone = self.nav_db.clone();
                let batch_counts =
                    tokio::task::spawn_blocking(move || -> Result<UpsertCounts, String> {
                        let mut conn = db_clone
                            .lock()
                            .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                        nav_repo::upsert_nav_batch(&mut conn, &chunk_schemes, &chunk_navs)
                            .map_err(|e| format!("SQLite batch upsert failed: {}", e))
                    })
                    .await
                    .map_err(|e| format!("Blocking task join error: {}", e))??;

                total_counts.inserted += batch_counts.inserted;
                total_counts.updated += batch_counts.updated;
            }

            info!(
                %frm,
                %to,
                total_parsed,
                inserted = total_counts.inserted,
                updated = total_counts.updated,
                "AMFI sync chunk committed"
            );

            // Always advance by request window so weekends/holidays terminate cleanly
            chunk_start = chunk_end + chrono::Duration::days(1);
        }

        // Only update scheme lifecycle status (`active` / `closed` / `reactivated`) if this was
        // a full sweep AND AMFI returned enough rows to prove the response wasn't empty/truncated.
        let mut lifecycle = LifecycleTransitionStats::default();
        if update_lifecycle {
            if total_parsed < MIN_ROWS_FOR_LIFECYCLE_UPDATE {
                warn!(
                    total_parsed,
                    threshold = MIN_ROWS_FOR_LIFECYCLE_UPDATE,
                    "Skipping scheme lifecycle update due to low parsed row count"
                );
            } else {
                let db_life = self.nav_db.clone();
                lifecycle = tokio::task::spawn_blocking(
                    move || -> Result<LifecycleTransitionStats, String> {
                        let mut conn = db_life
                            .lock()
                            .map_err(|_| "AMFI NAV database lock poisoned".to_string())?;
                        nav_repo::refresh_scheme_lifecycle_statuses(&mut conn, end_date).map_err(
                            |e| format!("Failed refreshing scheme lifecycle statuses: {}", e),
                        )
                    },
                )
                .await
                .map_err(|e| format!("Blocking task join error: {}", e))??;
            }
        }

        Ok((total_parsed, total_counts, lifecycle))
    }
}

/// Computes the start date for an automated sweep:
/// - If active/reactivated schemes exist in SQLite: `min(oldest_active_max + 1 day, today - 85 days)`.
/// - If no active schemes have history yet (fresh DB): `DEFAULT_SEED_DATE` (`2015-01-01`).
pub fn compute_auto_sweep_start_date(
    oldest_active_max: Option<NaiveDate>,
    today: NaiveDate,
) -> NaiveDate {
    let rolling_start = today - chrono::Duration::days(ROLLING_WINDOW_DAYS);
    match oldest_active_max {
        Some(max_d) => (max_d + chrono::Duration::days(1)).min(rolling_start),
        None => NaiveDate::parse_from_str(DEFAULT_SEED_DATE, "%Y-%m-%d").unwrap_or(rolling_start),
    }
}

/// Validates an AMFI response body:
/// - Returns `Ok(false)` when AMFI explicitly reports `"No data found on the basis of selected parameters"`
///   (e.g., holidays, weekends, or scheme types with zero records in that window).
/// - Returns `Err(...)` on HTML maintenance/502 pages or mid-stream truncated payloads.
/// - Returns `Ok(true)` when valid semicolon-separated NAV data is present.
pub fn validate_amfi_payload(raw_text: &str) -> Result<bool, String> {
    let trimmed_start = raw_text.trim_start();
    if trimmed_start.is_empty() {
        return Ok(false);
    }

    let head_lower = trimmed_start
        .chars()
        .take(600)
        .collect::<String>()
        .to_lowercase();

    if head_lower.contains("no data found on the basis of selected parameters") {
        return Ok(false);
    }

    if head_lower.starts_with("<html")
        || head_lower.starts_with("<!doctype")
        || head_lower.starts_with("<head")
        || head_lower.starts_with("<body")
    {
        return Err("AMFI returned an HTML maintenance/error page instead of NAV text".to_string());
    }

    // Truncation guard: if data rows exist, ensure the final non-empty line isn't cut mid-field
    if let Some(last_line) = raw_text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
    {
        if last_line.starts_with('<') {
            return Err("AMFI response ended with unexpected HTML error markup".to_string());
        }
        if last_line.contains(';') {
            let cols: Vec<&str> = last_line.split(';').collect();
            let last_col = cols.last().map(|s| s.trim()).unwrap_or("");
            if cols.len() < 6 || NaiveDate::parse_from_str(last_col, "%d-%b-%Y").is_err() {
                return Err(format!(
                    "AMFI response appears truncated mid-line: '{}'",
                    last_line
                ));
            }
        }
    }

    Ok(true)
}

/// Fetches AMFI text with exponential backoff retries (`5s -> 10s -> 20s`) and payload validation.
async fn fetch_amfi_with_retry(
    client: &reqwest::Client,
    url: &str,
    max_attempts: u32,
) -> Result<String, String> {
    let mut attempt = 1;
    loop {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(body) => match validate_amfi_payload(&body) {
                    Ok(true) => return Ok(body),
                    Ok(false) => return Ok(String::new()),
                    Err(validation_err) => {
                        if attempt >= max_attempts {
                            return Err(format!(
                                "AMFI payload validation failed after {} attempts ({}): {}",
                                attempt, url, validation_err
                            ));
                        }
                        warn!(attempt, max_attempts, reason = %validation_err, "AMFI payload validation warning; retrying");
                    }
                },
                Err(e) => {
                    if attempt >= max_attempts {
                        return Err(format!(
                            "Failed reading response body after {} attempts ({}): {}",
                            attempt, url, e
                        ));
                    }
                }
            },
            Ok(resp) => {
                let status = resp.status();
                if attempt >= max_attempts {
                    return Err(format!(
                        "HTTP {} from AMFI after {} attempts ({})",
                        status, attempt, url
                    ));
                }
                warn!(%status, attempt, max_attempts, "HTTP error from AMFI; retrying");
            }
            Err(e) => {
                if attempt >= max_attempts {
                    return Err(format!(
                        "Network error from AMFI after {} attempts ({}): {}",
                        attempt, url, e
                    ));
                }
                warn!(error = %e, attempt, max_attempts, "Network error from AMFI; retrying");
            }
        }

        let backoff_secs = 5_u64 * (1_u64 << (attempt - 1));
        sleep(Duration::from_secs(backoff_secs)).await;
        attempt += 1;
    }
}

/// Computes the next scheduled run in `Asia/Kolkata` across two daily slots:
/// - **10:30 AM IST** (captures T+1 international/FoF NAVs & late-reporting AMCs)
/// - **11:45 PM IST** (captures same-day domestic equity/debt/hybrid EOD NAVs)
pub fn next_ist_schedule(now_utc: DateTime<Utc>) -> (DateTime<Utc>, &'static str, Duration) {
    let now_ist = now_utc.with_timezone(&Kolkata);
    let today_ist = now_ist.date_naive();
    let tomorrow_ist = today_ist + chrono::Duration::days(1);

    let morning_time = NaiveTime::from_hms_opt(10, 30, 0).unwrap();
    let night_time = NaiveTime::from_hms_opt(23, 45, 0).unwrap();

    let candidates = [
        (
            Kolkata
                .from_local_datetime(&today_ist.and_time(morning_time))
                .single(),
            "scheduled_1030_ist",
        ),
        (
            Kolkata
                .from_local_datetime(&today_ist.and_time(night_time))
                .single(),
            "scheduled_2345_ist",
        ),
        (
            Kolkata
                .from_local_datetime(&tomorrow_ist.and_time(morning_time))
                .single(),
            "scheduled_1030_ist",
        ),
    ];

    for (dt_opt, label) in candidates {
        if let Some(dt_ist) = dt_opt
            && dt_ist > now_ist
        {
            let target_utc = dt_ist.with_timezone(&Utc);
            let wait = (target_utc - now_utc)
                .to_std()
                .unwrap_or_else(|_| Duration::from_secs(60));
            return (target_utc, label, wait);
        }
    }

    let fallback_utc = now_utc + chrono::Duration::hours(1);
    (
        fallback_utc,
        "scheduled_fallback",
        Duration::from_secs(3600),
    )
}

/// Background worker spawned at startup:
/// 1. Executes the two-phase auto-sync (`trigger = "startup"`).
/// 2. Sleeps until the next IST window (**10:30 AM IST** or **11:45 PM IST**) and repeats forever.
pub async fn start_background_sync_worker(coordinator: SyncCoordinator) {
    info!("Starting background AMFI NAV sync worker");
    match coordinator.run_auto_sync("startup").await {
        Ok(summary) => info!(message = %summary.message, "Startup sync complete"),
        Err(err) => error!(error = %err, "Startup sync failed"),
    }

    loop {
        let now_utc = Utc::now();
        let (next_utc, trigger_label, wait_dur) = next_ist_schedule(now_utc);
        let next_ist = next_utc.with_timezone(&Kolkata);

        info!(
            trigger = trigger_label,
            next_ist = %next_ist.format("%Y-%m-%d %H:%M"),
            wait_minutes = wait_dur.as_secs() / 60,
            "Next AMFI sync scheduled"
        );

        sleep(wait_dur).await;

        match coordinator.run_auto_sync(trigger_label).await {
            Ok(summary) => info!(trigger = trigger_label, message = %summary.message, "Scheduled sync complete"),
            Err(err) => error!(trigger = trigger_label, error = %err, "Scheduled sync failed"),
        }
    }
}

/// Dynamically resolved column indices parsed from AMFI's `Scheme Code;...` header row.
#[derive(Debug, Clone, Default)]
struct ColumnMap {
    headers: Vec<String>,
    scheme_code: Option<usize>,
    scheme_name: Option<usize>,
    isin_growth: Option<usize>,
    isin_reinv: Option<usize>,
    plan: Option<usize>,
    option: Option<usize>,
    nav: Option<usize>,
    repurchase_price: Option<usize>,
    sale_price: Option<usize>,
    date: Option<usize>,
}

impl ColumnMap {
    fn from_header(header_line: &str) -> Self {
        let mut map = Self::default();

        for (idx, raw_col) in header_line.split(';').enumerate() {
            let trimmed_col = raw_col.trim();
            map.headers.push(trimmed_col.to_string());

            let h = trimmed_col.to_lowercase();
            if h.contains("scheme code") {
                map.scheme_code = Some(idx);
            } else if h.contains("scheme name") {
                map.scheme_name = Some(idx);
            } else if h.contains("isin") {
                if map.isin_growth.is_none() {
                    map.isin_growth = Some(idx);
                } else if map.isin_reinv.is_none() {
                    map.isin_reinv = Some(idx);
                }
            } else if h == "plan" || h.contains("plan name") {
                map.plan = Some(idx);
            } else if h == "option" || h.contains("option name") {
                map.option = Some(idx);
            } else if h.contains("net asset value") || h == "nav" {
                map.nav = Some(idx);
            } else if h.contains("repurchase price") || h == "repurchase" {
                map.repurchase_price = Some(idx);
            } else if h.contains("sale price") || h == "sale" {
                map.sale_price = Some(idx);
            } else if h == "date" || h.contains("nav date") {
                map.date = Some(idx);
            }
        }

        map
    }

    fn is_valid(&self) -> bool {
        self.scheme_code.is_some()
            && self.scheme_name.is_some()
            && self.nav.is_some()
            && self.date.is_some()
    }

    fn fallback_default() -> Self {
        Self::from_header(
            "Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date",
        )
    }

    #[inline]
    fn get<'a>(cols: &'a [&'a str], idx: Option<usize>) -> &'a str {
        idx.and_then(|i| cols.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    }

    fn row_to_json(&self, cols: &[&str], amc_name: &str, raw_category: &str) -> String {
        let mut json = String::from("{");
        let mut first = true;

        for (idx, val) in cols.iter().enumerate() {
            let key = self
                .headers
                .get(idx)
                .filter(|k| !k.is_empty())
                .map(|k| k.as_str())
                .unwrap_or("unknown_col");

            if !first {
                json.push(',');
            }
            first = false;

            json.push('"');
            escape_json_str(key, &mut json);
            json.push_str("\":\"");
            escape_json_str(val.trim(), &mut json);
            json.push('"');
        }

        if !amc_name.is_empty() {
            if !first {
                json.push(',');
            }
            first = false;
            json.push_str(r#""AMC":""#);
            escape_json_str(amc_name, &mut json);
            json.push('"');
        }

        if !raw_category.is_empty() {
            if !first {
                json.push(',');
            }
            json.push_str(r#""Category":""#);
            escape_json_str(raw_category, &mut json);
            json.push('"');
        }

        json.push('}');
        json
    }
}

fn escape_json_str(input: &str, out: &mut String) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str(r#"\""#),
            '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#),
            '\r' => out.push_str(r#"\r"#),
            '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
}

#[inline]
fn parse_optional_price(raw: &str) -> Option<f64> {
    let cleaned = clean_placeholder(raw);
    if cleaned.is_empty() {
        None
    } else {
        cleaned
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    }
}

/// Parses AMFI's semicolon-separated text format while enforcing strict sanity checks:
/// - Rejects `nav <= 0.0`, `NaN`, or `Inf`.
/// - Rejects future dates beyond `max_allowed_date + 1 day`.
pub fn parse_amfi_text(raw_text: &str) -> (Vec<SchemeRecord>, Vec<NavRecord>) {
    let ceiling = SyncCoordinator::today_ist() + chrono::Duration::days(1);
    parse_amfi_text_with_ceiling(raw_text, ceiling).unwrap_or_else(|_| (Vec::new(), Vec::new()))
}

fn parse_amfi_text_with_ceiling(
    raw_text: &str,
    max_date: NaiveDate,
) -> Result<(Vec<SchemeRecord>, Vec<NavRecord>), String> {
    let mut schemes = Vec::new();
    let mut navs = Vec::new();

    let mut current_raw_cat = String::new();
    let mut current_cat = "Other".to_string();
    let mut current_amc = String::new();
    let mut col_map: Option<ColumnMap> = None;

    let date_ceiling = max_date + chrono::Duration::days(1);

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.contains(';') {
            let lower = trimmed.to_lowercase();
            if lower.contains("scheme code")
                && (lower.contains("net asset value")
                    || lower.split(';').any(|c| c.trim() == "nav"))
            {
                let parsed_map = ColumnMap::from_header(trimmed);
                if parsed_map.is_valid() {
                    col_map = Some(parsed_map);
                }
                continue;
            }
        }

        if !trimmed.contains(';') {
            if trimmed.starts_with("Open Ended")
                || trimmed.starts_with("Close Ended")
                || trimmed.starts_with("Interval")
            {
                current_raw_cat = trimmed.to_string();
                current_cat = simplify_category(trimmed);
            } else if !trimmed.starts_with('<') {
                current_amc = trimmed.to_string();
            }
            continue;
        }

        let active_map = col_map.get_or_insert_with(ColumnMap::fallback_default);
        let cols: Vec<&str> = trimmed.split(';').collect();

        let code_str = ColumnMap::get(&cols, active_map.scheme_code);
        let scheme_name = ColumnMap::get(&cols, active_map.scheme_name);
        let isin1_raw = ColumnMap::get(&cols, active_map.isin_growth);
        let isin2_raw = ColumnMap::get(&cols, active_map.isin_reinv);
        let plan_raw = ColumnMap::get(&cols, active_map.plan);
        let option_raw = ColumnMap::get(&cols, active_map.option);
        let nav_str = ColumnMap::get(&cols, active_map.nav);
        let repurchase_raw = ColumnMap::get(&cols, active_map.repurchase_price);
        let sale_raw = ColumnMap::get(&cols, active_map.sale_price);
        let date_str = ColumnMap::get(&cols, active_map.date);

        let Ok(scheme_code) = code_str.parse::<i64>() else {
            continue;
        };
        let Ok(nav) = nav_str.parse::<f64>() else {
            continue;
        };
        if !nav.is_finite() || nav <= 0.0 || scheme_name.is_empty() {
            continue;
        }

        let Ok(parsed_date) = NaiveDate::parse_from_str(date_str, "%d-%b-%Y") else {
            continue;
        };
        if parsed_date > date_ceiling {
            continue;
        }

        let iso_date = parsed_date.format("%Y-%m-%d").to_string();
        let repurchase_price = parse_optional_price(repurchase_raw);
        let sale_price = parse_optional_price(sale_raw);
        let raw_json = active_map.row_to_json(&cols, &current_amc, &current_raw_cat);

        schemes.push((
            scheme_code,
            clean_placeholder(isin1_raw),
            clean_placeholder(isin2_raw),
            scheme_name.to_string(),
            clean_placeholder(plan_raw),
            clean_placeholder(option_raw),
            current_amc.clone(),
            current_cat.clone(),
            current_raw_cat.clone(),
            raw_json,
        ));
        navs.push((scheme_code, iso_date, nav, repurchase_price, sale_price));
    }

    Ok((schemes, navs))
}

fn simplify_category(header: &str) -> String {
    let h = header.to_lowercase();
    if h.contains("equity") || h.contains("elss") || h.contains("index") || h.contains("etf") {
        "Equity".to_string()
    } else if h.contains("debt")
        || h.contains("liquid")
        || h.contains("gilt")
        || h.contains("money market")
        || h.contains("overnight")
    {
        "Debt".to_string()
    } else if h.contains("hybrid") || h.contains("balanced") || h.contains("arbitrage") {
        "Hybrid".to_string()
    } else {
        "Other".to_string()
    }
}

fn clean_placeholder(raw: &str) -> String {
    let t = raw.trim();
    if t == "-" || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("n.a.") {
        String::new()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_auto_sweep_start_date_per_fund_vs_85d_window() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let rolling_85 = today - chrono::Duration::days(85);

        assert_eq!(
            compute_auto_sweep_start_date(None, today),
            NaiveDate::parse_from_str(DEFAULT_SEED_DATE, "%Y-%m-%d").unwrap()
        );

        let recent_max = Some(NaiveDate::from_ymd_opt(2026, 12, 19).unwrap());
        assert_eq!(compute_auto_sweep_start_date(recent_max, today), rolling_85);

        let outage_max = Some(NaiveDate::from_ymd_opt(2026, 9, 18).unwrap());
        assert_eq!(
            compute_auto_sweep_start_date(outage_max, today),
            NaiveDate::from_ymd_opt(2026, 9, 19).unwrap()
        );
    }

    #[test]
    fn test_ist_scheduler_picks_1030_and_2345_ist_accurately() {
        let morning_utc = Utc.with_ymd_and_hms(2026, 12, 22, 1, 15, 0).unwrap();
        let (target1, label1, wait1) = next_ist_schedule(morning_utc);
        assert_eq!(label1, "scheduled_1030_ist");
        assert_eq!(
            target1,
            Utc.with_ymd_and_hms(2026, 12, 22, 5, 0, 0).unwrap()
        );
        assert_eq!(wait1.as_secs(), 3 * 3600 + 45 * 60);

        let afternoon_utc = Utc.with_ymd_and_hms(2026, 12, 22, 8, 30, 0).unwrap();
        let (target2, label2, _) = next_ist_schedule(afternoon_utc);
        assert_eq!(label2, "scheduled_2345_ist");
        assert_eq!(
            target2,
            Utc.with_ymd_and_hms(2026, 12, 22, 18, 15, 0).unwrap()
        );

        let late_utc = Utc.with_ymd_and_hms(2026, 12, 22, 18, 20, 0).unwrap();
        let (target3, label3, _) = next_ist_schedule(late_utc);
        assert_eq!(label3, "scheduled_1030_ist");
        assert_eq!(
            target3,
            Utc.with_ymd_and_hms(2026, 12, 23, 5, 0, 0).unwrap()
        );
    }

    #[test]
    fn test_payload_validation_handles_no_data_html_and_rejects_errors() {
        let no_data_html = "<!DOCTYPE html><html><body>No data found on the basis of selected parameters for this report</body></html>";
        assert_eq!(validate_amfi_payload(no_data_html), Ok(false));

        assert!(
            validate_amfi_payload("<html><head><title>502 Bad Gateway</title></head></html>")
                .is_err()
        );

        assert_eq!(validate_amfi_payload("   \n  "), Ok(false));

        let truncated = "\
Scheme Code;Scheme Name;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Net Asset Value;Repurchase Price;Sale Price;Date
122639;Parag Parikh Flexi Cap Fund;INF879O01027;-;88.42;87.50;88.42;18-Dec-2026
122640;HDFC Mid Cap Fund;INF179K01XQ0;-;210.5";
        assert!(validate_amfi_payload(truncated).is_err());

        let valid = "\
Scheme Code;Scheme Name;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Net Asset Value;Repurchase Price;Sale Price;Date
122639;Parag Parikh Flexi Cap Fund;INF879O01027;-;88.42;87.50;88.42;18-Dec-2026
";
        assert_eq!(validate_amfi_payload(valid), Ok(true));
    }

    #[test]
    fn test_parser_rejects_zero_negative_and_future_navs() {
        let ceiling = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let sample = "\
Scheme Code;Scheme Name;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Net Asset Value;Repurchase Price;Sale Price;Date
Open Ended Schemes(Equity Scheme - Flexi Cap Fund)
PPFAS Mutual Fund
122639;Valid Fund;INF879O01027;-;88.42;-;-;21-Dec-2026
122640;Zero NAV Fund;INF879O01028;-;0.0000;-;-;21-Dec-2026
122641;Negative NAV Fund;INF879O01029;-;-12.50;-;-;21-Dec-2026
122642;Future Bogus Date Fund;INF879O01030;-;95.00;-;-;25-Dec-2026
";
        let (schemes, navs) = parse_amfi_text_with_ceiling(sample, ceiling).unwrap();
        assert_eq!(schemes.len(), 1);
        assert_eq!(navs.len(), 1);
        assert_eq!(navs[0].0, 122639);
    }
}
