use super::cams_portal::{CamsPortalRequest, submit_cams_portal_form};
use crate::browser_auto::{config::BrowserAutoConfig, repository::schedule_store::{self, BrowserScheduleRecord}};
use crate::state::AppState;
use chrono::{DateTime, NaiveTime, TimeZone, Utc};
use std::time::Duration;
use tracing::{debug, error, info, warn};

pub fn is_schedule_due_at(rec: &BrowserScheduleRecord, now_utc: DateTime<Utc>, ist_hour: u32, ist_minute: u32) -> bool {
    if !rec.enabled || rec.interval_days == 0 { return false; }
    if let Some(retry_str) = rec.next_retry_at.as_deref()
        && let Some(retry_dt) = schedule_store::parse_utc_db_ts(retry_str)
    {
        return now_utc >= retry_dt;
    }
    if let Some(sched_str) = rec.next_scheduled_at.as_deref()
        && let Some(sched_dt) = schedule_store::parse_utc_db_ts(sched_str)
    {
        return now_utc >= sched_dt;
    }
    let Some(last_str) = rec.last_requested_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { return true; };
    let Some(last_dt) = schedule_store::parse_utc_db_ts(last_str) else { return true; };
    let tz = crate::utils::configured_tz();
    let target_date = last_dt.with_timezone(&tz).date_naive() + chrono::Duration::days(rec.interval_days as i64);
    let target_time = NaiveTime::from_hms_opt(ist_hour.min(23), ist_minute.min(59), 0).unwrap_or_else(|| NaiveTime::from_hms_opt(8, 0, 0).unwrap());
    let now_local = now_utc.with_timezone(&tz);
    let ndt = target_date.and_time(target_time);
    match tz.from_local_datetime(&ndt).single().or_else(|| tz.from_local_datetime(&ndt).earliest()) {
        Some(target_dt) => now_local >= target_dt,
        None => now_local.date_naive() >= target_date,
    }
}

pub fn schedule_delayed_inbox_sync(state: AppState, user_id: String) {
    let delays = BrowserAutoConfig::load().effective_post_request_delays();
    info!(%user_id, ?delays, "Scheduled multi-step post-CAS-request IMAP inbox sync");
    tokio::spawn(async move {
        let Some(cams) = state.cams_auto_provider.clone() else { return; };
        for (idx, wait_s) in delays.into_iter().enumerate() {
            let attempt = idx + 1;
            tokio::time::sleep(Duration::from_secs(wait_s)).await;
            match cams.sync_user_inbox(&state, &user_id).await {
                Ok(pdfs) => {
                    info!(%user_id, attempt, pdfs_processed = pdfs, "Post-CAS IMAP sync attempt finished");
                    if pdfs > 0 { break; }
                }
                Err(e) => warn!(%user_id, attempt, error = %e, "Post-CAS IMAP sync attempt failed"),
            }
        }
    });
}

pub async fn run_scheduled_request_for_record(state: &AppState, rec: &BrowserScheduleRecord) -> Result<(), String> {
    run_scheduled_request_with_from(state, rec, None).await
}

pub async fn run_scheduled_request_with_from(state: &AppState, rec: &BrowserScheduleRecord, custom_from: Option<String>) -> Result<(), String> {
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() { return Ok(()); }
    let priv_ok = state.identity_provider.as_ref().map(|id| id.can_request_daily_cas(&rec.user_id)).unwrap_or(false);
    let min_days = schedule_store::min_interval_days_for_privilege(priv_ok);
    if rec.interval_days < min_days
        && let Some(last_dt) = rec.last_requested_at.as_deref().and_then(schedule_store::parse_utc_db_ts)
        && (Utc::now() - last_dt).num_days() < i64::from(min_days)
    {
        debug!(user_id = %rec.user_id, min_days, "Deferring schedule clamped to standard minimum interval");
        return Ok(());
    }
    let attempt_no = rec.failed_attempts + 1;
    info!(user_id = %rec.user_id, attempt = attempt_no, max_attempts = cfg.max_daily_attempts, "Triggering scheduled CAMS portal CAS request");
    let res: Result<String, String> = async {
        let creds = state.cams_auto_provider.as_ref().ok_or("CamsAutomationProvider missing")?.get_cas_credentials(&rec.user_id)?;
        let req = CamsPortalRequest { email: creds.email, pan: creds.pan, pdf_password: creds.pdf_password, from_date: custom_from, to_date: None, dry_run: None };
        let rep = submit_cams_portal_form(&cfg, &req).await?;
        if rep.submitted {
            let next_iso = schedule_store::record_submission(&rec.user_id, &format!("Scheduled CAS Requested ({} → {})", rep.from_date, rep.to_date), priv_ok);
            info!(user_id = %rec.user_id, from = %rep.from_date, to = %rep.to_date, ?next_iso, "Scheduled CAMS portal request submitted");
            schedule_delayed_inbox_sync(state.clone(), rec.user_id.clone());
        } else {
            info!(user_id = %rec.user_id, message = %rep.message, "Scheduled CAMS portal dry-run completed");
        }
        Ok(rep.message)
    }.await;
    if let Err(err) = res {
        let (att, retry_iso, next_iso) = schedule_store::record_failure(&rec.user_id, &err, priv_ok);
        if let Some(rt) = retry_iso {
            warn!(user_id = %rec.user_id, attempt = att, next_retry_at = %rt, error = %err, "Scheduled CAS portal request failed; scheduled exponential backoff retry");
        } else {
            error!(user_id = %rec.user_id, attempts = att, ?next_iso, error = %err, "Exhausted daily CAMS portal attempts; deferred to next cycle");
            let _ = state.nav_events_tx.send(serde_json::json!({ "kind": "cams_sync_error", "user_id": rec.user_id, "message": format!("Scheduled CAMS CAS request failed after {att} attempts: {err}") }).to_string());
        }
        return Err(err);
    }
    Ok(())
}

pub async fn start_background_browser_scheduler(state: AppState) {
    info!("[browser_auto] Background CAS request scheduler active");
    loop {
        let cfg = BrowserAutoConfig::load();
        tokio::time::sleep(Duration::from_secs(cfg.poll_interval_secs.max(30))).await;
        if !cfg.is_enabled() {
            debug!(enabled = cfg.enabled, mode = %cfg.mode, "[browser_auto] Scheduler poll skipped (disabled)");
            continue;
        }
        let Ok(list) = schedule_store::list_active_schedules() else { continue; };
        debug!(active_schedules = list.len(), "[browser_auto] Scheduler poll tick");
        let gap_secs = cfg.min_user_gap_secs as i64;
        for rec in list {
            let now = Utc::now();
            if !is_schedule_due_at(&rec, now, cfg.request_ist_hour, cfg.request_ist_minute) { continue; }
            if gap_secs > 0
                && let Some(last_any) = schedule_store::latest_global_request_utc()
                && (now - last_any).num_seconds() < gap_secs
            {
                warn!(user_id = %rec.user_id, min_gap_secs = gap_secs, "Deferring due CAMS portal request for cross-user cooldown");
                break;
            }
            let _ = run_scheduled_request_for_record(&state, &rec).await;
        }
    }
}
