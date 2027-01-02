use super::coordinator::SyncCoordinator;
use crate::nav_sync::config::NavSyncConfig;
use chrono::{DateTime, NaiveTime, TimeZone, Utc};
use std::time::Duration;
use tokio::time::sleep;
use tracing::{error, info};

pub fn next_ist_schedule(now_utc: DateTime<Utc>) -> (DateTime<Utc>, &'static str, Duration) {
    let cfg = NavSyncConfig::load();
    let tz = crate::utils::configured_tz();
    let now_local = now_utc.with_timezone(&tz);
    let (today_d, tomorrow_d) = (now_local.date_naive(), now_local.date_naive() + chrono::Duration::days(1));
    let morning = NaiveTime::from_hms_opt(cfg.morning_ist_hour, cfg.morning_ist_minute, 0).unwrap_or_else(|| NaiveTime::from_hms_opt(10, 30, 0).unwrap());
    let night = NaiveTime::from_hms_opt(cfg.night_ist_hour, cfg.night_ist_minute, 0).unwrap_or_else(|| NaiveTime::from_hms_opt(23, 45, 0).unwrap());
    let resolve = |ndt| tz.from_local_datetime(&ndt).single().or_else(|| tz.from_local_datetime(&ndt).earliest());

    for (dt_opt, label) in [
        (resolve(today_d.and_time(morning)), "scheduled_morning_ist"),
        (resolve(today_d.and_time(night)), "scheduled_night_ist"),
        (resolve(tomorrow_d.and_time(morning)), "scheduled_morning_ist"),
    ] {
        if let Some(dt_local) = dt_opt && dt_local > now_local {
            let target_utc = dt_local.with_timezone(&Utc);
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

    let mut last_hole_sweep_date: Option<chrono::NaiveDate> = None;
    loop {
        let (next_utc, label, wait_dur) = next_ist_schedule(Utc::now());
        let tz = crate::utils::configured_tz();
        info!(trigger = label, %tz, next_local = %next_utc.with_timezone(&tz).format("%Y-%m-%d %H:%M"), wait_minutes = wait_dur.as_secs() / 60, "Next AMFI sync scheduled");
        sleep(wait_dur).await;
        match coordinator.run_auto_sync(label).await {
            Ok(s) => info!(trigger = label, message = %s.message, "Scheduled sync complete"),
            Err(e) => error!(trigger = label, error = %e, "Scheduled sync failed"),
        }
        let cfg = NavSyncConfig::load();
        let now_local = crate::utils::now_configured_tz();
        let today_d = now_local.date_naive();
        if cfg.weekly_hole_check_enabled
            && last_hole_sweep_date != Some(today_d)
            && now_local.format("%a").to_string().eq_ignore_ascii_case(cfg.weekly_hole_check_weekday.trim())
        {
            last_hole_sweep_date = Some(today_d);
            if let Err(e) = coordinator.run_weekly_hole_sweep().await {
                error!(error = %e, "Weekly NAV hole sweep failed");
            }
        }
    }
}
