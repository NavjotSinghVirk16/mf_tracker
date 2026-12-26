use super::cams_portal::{CamsPortalRequest, submit_cams_portal_form};
use crate::browser_auto::{config::BrowserAutoConfig, repository::schedule_store::{self, BrowserScheduleRecord}};
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use std::time::Duration;
use tracing::{error, info};

pub fn is_schedule_due_at(rec: &BrowserScheduleRecord, now_utc: DateTime<Utc>, ist_hour: u32, ist_minute: u32) -> bool {
    if rec.interval_days == 0 { return false; }
    let Some(last_str) = rec.last_requested_at.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return true; // 1st run is immediate
    };
    let Ok(last_naive) = NaiveDateTime::parse_from_str(last_str, "%Y-%m-%d %H:%M:%S") else {
        return true;
    };
    let last_ist_date = Utc.from_utc_datetime(&last_naive).with_timezone(&Kolkata).date_naive();
    let target_date = last_ist_date + chrono::Duration::days(rec.interval_days as i64);
    let target_time = NaiveTime::from_hms_opt(ist_hour.min(23), ist_minute.min(59), 0).unwrap_or_else(|| NaiveTime::from_hms_opt(8, 0, 0).unwrap());
    let now_ist = now_utc.with_timezone(&Kolkata);
    match Kolkata.from_local_datetime(&target_date.and_time(target_time)).single() {
        Some(target_ist) => now_ist >= target_ist,
        None => now_ist.date_naive() >= target_date,
    }
}

pub fn schedule_delayed_inbox_sync(user_id: String, _vault_password: Option<String>, _bearer_token: Option<String>) {
    let delay_secs = BrowserAutoConfig::load().post_request_sync_delay_secs.max(15);
    info!(%user_id, delay_secs, "Scheduled post-CAS-request IMAP inbox sync via loopback");
    tokio::spawn(async move {
        for (attempt, wait_s) in [(1u8, delay_secs), (2u8, 180u64)] {
            tokio::time::sleep(Duration::from_secs(wait_s)).await;
            let client = reqwest::Client::new();
            let lurl = crate::config::AppConfig::loopback_url("/api/auth/internal/vault-session");
            let lr = match client.post(&lurl).json(&serde_json::json!({ "user_id": user_id })).send().await {
                Ok(r) => r,
                Err(e) => { error!(%user_id, attempt, error = %e, "Post-CAS vault-session HTTP call failed"); return; }
            };
            let lv: serde_json::Value = lr.json().await.unwrap_or_default();
            let Some(tok) = lv["token"].as_str().map(str::to_string) else {
                error!(%user_id, attempt, body = %lv, "Post-CAS vault-session did not return a token");
                return;
            };
            let surl = crate::config::AppConfig::loopback_url("/api/cams-auto/imap-sync");
            let sres = client.post(&surl).bearer_auth(&tok).send().await;
            let _ = client.post(&crate::config::AppConfig::loopback_url("/api/auth/logout")).bearer_auth(&tok).send().await;
            match sres {
                Ok(r) => {
                    let st = r.status();
                    let body: serde_json::Value = r.json().await.unwrap_or_default();
                    let pdfs = body["pdfs_processed"].as_u64().unwrap_or(0);
                    info!(%user_id, attempt, status = %st, pdfs_processed = pdfs, "Post-CAS IMAP sync attempt finished");
                    if st.is_success() && pdfs > 0 { break; }
                }
                Err(e) => error!(%user_id, attempt, error = %e, "Post-CAS IMAP sync HTTP call failed"),
            }
        }
    });
}
pub async fn run_scheduled_request_for_record(rec: &BrowserScheduleRecord) -> Result<(), String> {
    let cfg = BrowserAutoConfig::load();
    if !cfg.is_enabled() { return Ok(()); }
    let client = reqwest::Client::new();
    let lurl = crate::config::AppConfig::loopback_url("/api/auth/internal/vault-session");
    let lr = client.post(&lurl).json(&serde_json::json!({ "user_id": rec.user_id })).send().await.map_err(|e| e.to_string())?;
    if !lr.status().is_success() { return Err("Loopback vault session failed".into()); }
    let tok = lr.json::<serde_json::Value>().await.ok().and_then(|v| v["token"].as_str().map(str::to_string)).ok_or("Missing token")?;

    let curl = crate::config::AppConfig::loopback_url("/api/cams-auto/internal/cas-creds");
    let creds: serde_json::Value = client.get(&curl).bearer_auth(&tok).send().await.map_err(|e| e.to_string())?.json().await.unwrap_or_default();
    let _ = client.post(&crate::config::AppConfig::loopback_url("/api/auth/logout")).bearer_auth(&tok).send().await;

    let req = CamsPortalRequest {
        email: creds["email"].as_str().unwrap_or("").to_string(),
        pan: creds["pan"].as_str().unwrap_or("").to_string(),
        pdf_password: creds["pdf_password"].as_str().unwrap_or("").to_string(),
        from_date: None, to_date: None, dry_run: None,
    };
    let rep = submit_cams_portal_form(&cfg, &req).await?;
    if rep.submitted {
        schedule_store::record_submission(&rec.user_id, &format!("Scheduled CAS Requested ({} → {})", rep.from_date, rep.to_date));
        schedule_delayed_inbox_sync(rec.user_id.clone(), Some(rec.vault_password.clone()), None);
    }
    Ok(())
}

pub async fn start_background_browser_scheduler() {
    info!("[browser_auto] Background CAS request scheduler active");
    loop {
        let cfg = BrowserAutoConfig::load();
        let interval = Duration::from_secs(cfg.poll_interval_secs.max(30));
        tokio::time::sleep(interval).await;
        if !cfg.is_enabled() { continue; }
        if let Ok(list) = schedule_store::list_active_schedules() {
            for rec in list {
                if is_schedule_due_at(&rec, Utc::now(), cfg.request_ist_hour, cfg.request_ist_minute)
                    && let Err(e) = run_scheduled_request_for_record(&rec).await
                {
                    error!(user_id = %rec.user_id, error = %e, "Scheduled browser CAS request failed");
                }
            }
        }
    }
}
