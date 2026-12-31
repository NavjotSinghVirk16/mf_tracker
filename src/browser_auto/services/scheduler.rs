use super::cams_portal::{CamsPortalRequest, submit_cams_portal_form};
use crate::browser_auto::{config::BrowserAutoConfig, repository::schedule_store::{self, BrowserScheduleRecord}};
use crate::state::AppState;
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeZone, Utc};
use std::time::Duration;
use tracing::{error, info};

pub fn is_schedule_due_at(rec: &BrowserScheduleRecord, now_utc: DateTime<Utc>, ist_hour: u32, ist_minute: u32) -> bool {
    if !rec.enabled || rec.interval_days == 0 { return false; }
    let Some(last_str) = rec.last_requested_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return true; // 1st run is immediate
    };
    let Ok(last_naive) = NaiveDateTime::parse_from_str(last_str, "%Y-%m-%d %H:%M:%S") else {
        return true;
    };
    let tz = crate::utils::configured_tz();
    let last_local_date = Utc.from_utc_datetime(&last_naive).with_timezone(&tz).date_naive();
    let target_date = last_local_date + chrono::Duration::days(rec.interval_days as i64);
    let target_time = NaiveTime::from_hms_opt(ist_hour.min(23), ist_minute.min(59), 0).unwrap_or_else(|| NaiveTime::from_hms_opt(8, 0, 0).unwrap());
    let now_local = now_utc.with_timezone(&tz);
    let ndt = target_date.and_time(target_time);
    match tz.from_local_datetime(&ndt).single().or_else(|| tz.from_local_datetime(&ndt).earliest()) {
        Some(target_dt) => now_local >= target_dt,
        None => now_local.date_naive() >= target_date,
    }
}

pub fn schedule_delayed_inbox_sync(state: AppState, user_id: String) {
    let delay_secs = BrowserAutoConfig::load().post_request_sync_delay_secs.max(15);
    info!(%user_id, delay_secs, "Scheduled post-CAS-request IMAP inbox sync");
    tokio::spawn(async move {
        let Some(cams) = state.cams_auto_provider.clone() else { return; };
        for (attempt, wait_s) in [(1u8, delay_secs), (2u8, 180u64)] {
            tokio::time::sleep(Duration::from_secs(wait_s)).await;
            match cams.sync_user_inbox(&state, &user_id).await {
                Ok(pdfs) => {
                    info!(%user_id, attempt, pdfs_processed = pdfs, "Post-CAS IMAP sync attempt finished");
                    if pdfs > 0 { break; }
                }
                Err(e) => error!(%user_id, attempt, error = %e, "Post-CAS IMAP sync failed"),
            }
        }
    });
}

pub async fn run_scheduled_request_for_record(state: &AppState, rec: &BrowserScheduleRecord) -> Result<(), String> {
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() { return Ok(()); }
    let creds = state.cams_auto_provider.as_ref().ok_or("CamsAutomationProvider missing")?.get_cas_credentials(&rec.user_id)?;
    let req = CamsPortalRequest { email: creds.email, pan: creds.pan, pdf_password: creds.pdf_password, from_date: None, to_date: None, dry_run: None };
    let rep = submit_cams_portal_form(&cfg, &req).await?;
    if rep.submitted {
        schedule_store::record_submission(&rec.user_id, &format!("Scheduled CAS Requested ({} → {})", rep.from_date, rep.to_date));
        schedule_delayed_inbox_sync(state.clone(), rec.user_id.clone());
    }
    Ok(())
}

pub async fn start_background_browser_scheduler(state: AppState) {
    info!("[browser_auto] Background CAS request scheduler active");
    loop {
        let cfg = BrowserAutoConfig::load();
        tokio::time::sleep(Duration::from_secs(cfg.poll_interval_secs.max(30))).await;
        if !cfg.is_enabled() { continue; }
        if let Ok(list) = schedule_store::list_active_schedules() {
            for rec in list {
                if is_schedule_due_at(&rec, Utc::now(), cfg.request_ist_hour, cfg.request_ist_minute)
                    && let Err(e) = run_scheduled_request_for_record(&state, &rec).await
                {
                    error!(user_id = %rec.user_id, error = %e, "Scheduled browser CAS request failed");
                }
            }
        }
    }
}
