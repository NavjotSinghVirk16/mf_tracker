use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NavSyncConfig {
    pub rolling_window_days: i64,
    pub default_seed_date: String,
    pub min_rows_for_lifecycle_update: usize,
    pub morning_ist_hour: u32,
    pub morning_ist_minute: u32,
    pub night_ist_hour: u32,
    pub night_ist_minute: u32,
    pub stale_days_threshold: i64,
    pub lifecycle_closed_days: i64,
    pub http_timeout_secs: u64,
    pub max_retries: u32,
    pub sse_keepalive_secs: u64,
}

impl Default for NavSyncConfig {
    fn default() -> Self {
        Self {
            rolling_window_days: 85,
            default_seed_date: "2006-04-01".to_string(),
            min_rows_for_lifecycle_update: 10_000,
            morning_ist_hour: 10,
            morning_ist_minute: 30,
            night_ist_hour: 23,
            night_ist_minute: 45,
            stale_days_threshold: 5,
            lifecycle_closed_days: 100,
            http_timeout_secs: 90,
            max_retries: 4,
            sse_keepalive_secs: 25,
        }
    }
}
impl NavSyncConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("nav_sync");
        if let Some(v) = env::var("NAV_ROLLING_WINDOW_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.rolling_window_days = v; }
        if let Some(v) = env::var("NAV_DEFAULT_SEED_DATE").ok().filter(|s| !s.trim().is_empty()) { cfg.default_seed_date = v; }
        if let Some(v) = env::var("NAV_MIN_LIFECYCLE_ROWS").ok().and_then(|s| s.parse().ok()) { cfg.min_rows_for_lifecycle_update = v; }
        if let Some(v) = env::var("NAV_STALE_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.stale_days_threshold = v; }
        if let Some(v) = env::var("NAV_CLOSED_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.lifecycle_closed_days = v; }
        if let Some(v) = env::var("NAV_HTTP_TIMEOUT_SECS").ok().and_then(|s| s.parse().ok()) { cfg.http_timeout_secs = v; }
        if let Some(v) = env::var("NAV_MAX_RETRIES").ok().and_then(|s| s.parse().ok()) { cfg.max_retries = v; }
        cfg
    }
}
