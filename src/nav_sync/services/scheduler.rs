use super::coordinator::SyncCoordinator;
use crate::nav_sync::config::NavSyncConfig;
use chrono::{DateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use std::time::Duration;
use tokio::time::sleep;
use tracing::{error, info};

pub fn next_ist_schedule(now_utc: DateTime<Utc>) -> (DateTime<Utc>, &'static str, Duration) {
    let cfg = NavSyncConfig::load();
    let now_ist = now_utc.with_timezone(&Kolkata);
    let (today_ist, tomorrow_ist) = (now_ist.date_naive(), now_ist.date_naive() + chrono::Duration::days(1));
    let morning = NaiveTime::from_hms_opt(cfg.morning_ist_hour, cfg.morning_ist_minute, 0).unwrap_or_else(|| NaiveTime::from_hms_opt(10, 30, 0).unwrap());
    let night = NaiveTime::from_hms_opt(cfg.night_ist_hour, cfg.night_ist_minute, 0).unwrap_or_else(|| NaiveTime::from_hms_opt(23, 45, 0).unwrap());

    for (dt_opt, label) in [
        (Kolkata.from_local_datetime(&today_ist.and_time(morning)).single(), "scheduled_morning_ist"),
        (Kolkata.from_local_datetime(&today_ist.and_time(night)).single(), "scheduled_night_ist"),
        (Kolkata.from_local_datetime(&tomorrow_ist.and_time(morning)).single(), "scheduled_morning_ist"),
    ] {
        if let Some(dt_ist) = dt_opt && dt_ist > now_ist {
            let target_utc = dt_ist.with_timezone(&Utc);
            return (target_utc, label, (target_utc - now_utc).to_std().unwrap_or(Duration::from_secs(60)));
        }
    }
    (now_utc + chrono::Duration::hours(1), "scheduled_fallback", Duration::from_secs(3600))
}

pub async fn start_background_sync_worker(coordinator: SyncCoordinator, startup_ready: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    info!("Starting background AMFI NAV sync worker");
    match coordinator.run_auto_sync("startup").await {
        Ok(s) => info!(message = %s.message, "Startup sync complete"),
        Err(e) => error!(error = %e, "Startup sync failed"),
    }
    startup_ready.store(true, std::sync::atomic::Ordering::Release);

    loop {
        let (next_utc, label, wait_dur) = next_ist_schedule(Utc::now());
        info!(trigger = label, next_ist = %next_utc.with_timezone(&Kolkata).format("%Y-%m-%d %H:%M"), wait_minutes = wait_dur.as_secs() / 60, "Next AMFI sync scheduled");
        sleep(wait_dur).await;
        match coordinator.run_auto_sync(label).await {
            Ok(s) => info!(trigger = label, message = %s.message, "Scheduled sync complete"),
            Err(e) => error!(trigger = label, error = %e, "Scheduled sync failed"),
        }
    }
}
