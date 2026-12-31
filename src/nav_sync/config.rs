use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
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
    pub retry_backoff_base_secs: u64,
    pub chunk_delay_ms: u64,
    pub scheme_types: Vec<u8>,
    pub user_agent: String,
    pub recent_runs_limit: i64,
    pub search_limit: i64,
    pub readonly_cache_kb: i64,
    pub rw_cache_kb: i64,
    pub sse_keepalive_secs: u64,
    pub isin_stitch_max_nav_jump_ratio: f64,
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub gemini_auto_hint_subscribed: bool,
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
            retry_backoff_base_secs: 5,
            chunk_delay_ms: 500,
            scheme_types: vec![1, 2, 3],
            user_agent: "Mozilla/5.0 (compatible; mf_tracker/1.0)".to_string(),
            recent_runs_limit: 10,
            search_limit: 50,
            readonly_cache_kb: 16_000,
            rw_cache_kb: 32_000,
            sse_keepalive_secs: 25,
            isin_stitch_max_nav_jump_ratio: 2.0,
            gemini_api_key: String::new(),
            gemini_model: "gemini-3.5-flash-lite".to_string(),
            gemini_auto_hint_subscribed: false,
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
        if let Some(v) = env::var("NAV_RETRY_BACKOFF_SECS").ok().and_then(|s| s.parse().ok()) { cfg.retry_backoff_base_secs = v; }
        if let Some(v) = env::var("NAV_CHUNK_DELAY_MS").ok().and_then(|s| s.parse().ok()) { cfg.chunk_delay_ms = v; }
        if let Some(v) = env::var("NAV_SSE_KEEPALIVE_SECS").ok().and_then(|s| s.parse().ok()) { cfg.sse_keepalive_secs = v; }
        if let Some(v) = env::var("NAV_GEMINI_API_KEY").ok().filter(|s| !s.trim().is_empty()) { cfg.gemini_api_key = v.trim().to_string(); }
        if let Some(v) = env::var("NAV_GEMINI_MODEL").ok().filter(|s| !s.trim().is_empty()) { cfg.gemini_model = v.trim().to_string(); }
        if let Ok(v) = env::var("NAV_GEMINI_AUTO_HINT") {
            let t = v.trim();
            if !t.is_empty() { cfg.gemini_auto_hint_subscribed = t.eq_ignore_ascii_case("true"); }
        }
        cfg
    }
}
