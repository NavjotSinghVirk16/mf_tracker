use std::env;

crate::define_module_config! {
    module: "nav_sync",
    title: "AMFI NAV Sync & 100-Day Lifecycle",
    description: "Rolling sweep window, IST sync schedule, and scheme closure thresholds.",
    struct NavSyncConfig {
        rolling_window_days: i64 = 85 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_ROLLING_WINDOW_DAYS"), label: "Rolling Sweep Window", description: "Number of days swept backward on every automatic AMFI NAV sync run.", min: 1.0, max: 90.0, unit: "days" },
        default_seed_date: String = "2006-04-01".to_string() => { kind: "string", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_DEFAULT_SEED_DATE"), label: "Empty DB Historical Seed Date", description: "Start date (YYYY-MM-DD) used when seeding a brand-new empty amfi_nav.db.", example: "2006-04-01" },
        morning_ist_hour: u32 = 10 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Morning Sync Hour (TZ)", description: "Hour of day (0-23 in configured TZ) for the morning AMFI NAV sync.", min: 0.0, max: 23.0 },
        morning_ist_minute: u32 = 30 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Morning Sync Minute (TZ)", description: "Minute of hour (0-59) for the morning AMFI NAV sync.", min: 0.0, max: 59.0 },
        night_ist_hour: u32 = 23 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Night Sync Hour (TZ)", description: "Hour of day (0-23 in configured TZ) for the night AMFI NAV sync.", min: 0.0, max: 23.0 },
        night_ist_minute: u32 = 45 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Night Sync Minute (TZ)", description: "Minute of hour (0-59) for the night AMFI NAV sync.", min: 0.0, max: 59.0 },
        stale_days_threshold: i64 = 5 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_STALE_DAYS"), label: "Held Scheme Stale Alert", description: "Calendar days without a fresh NAV before flagging a held scheme as stale.", min: 1.0, max: 60.0, unit: "days" },
        lifecycle_closed_days: i64 = 100 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_CLOSED_DAYS"), label: "Scheme Closure Grace", description: "Days with zero NAV updates before marking an AMFI scheme as closed.", min: 30.0, max: 365.0, unit: "days" },
        min_rows_for_lifecycle_update: usize = 10_000 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_MIN_LIFECYCLE_ROWS"), label: "Min Rows for Lifecycle Check", description: "Minimum NAV rows required in the 100-day window before running closure checks.", min: 1.0, unit: "rows" },
        isin_stitch_max_nav_jump_ratio: f64 = 2.0 => { kind: "float", categories: &["AMFI NAV Sync", "AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_ISIN_STITCH_MAX_RATIO"), label: "Multi-Scheme ISIN Stitch Max NAV Ratio", description: "Maximum boundary NAV jump ratio allowed when auto-stitching predecessor/successor codes.", min: 1.05, max: 20.0 },
        http_timeout_secs: u64 = 90 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_HTTP_TIMEOUT_SECS"), label: "AMFI HTTP Timeout", description: "HTTP request timeout for AMFI NAV portal downloads.", min: 10.0, max: 600.0, unit: "secs" },
        max_retries: u32 = 4 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_MAX_RETRIES"), label: "AMFI Max Retry Attempts", description: "Maximum retry attempts per AMFI chunk on network or truncation errors.", min: 1.0, max: 15.0 },
        retry_backoff_base_secs: u64 = 5 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_RETRY_BACKOFF_SECS"), label: "Retry Backoff Base", description: "Base exponential backoff delay between AMFI retries.", min: 1.0, max: 120.0, unit: "secs" },
        chunk_delay_ms: u64 = 500 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_CHUNK_DELAY_MS"), label: "Delay Between Chunks", description: "Polite delay between sequential AMFI scheme-type requests.", min: 0.0, max: 10000.0, unit: "ms" },
        scheme_types: Vec<u8> = vec![1, 2, 3] => { kind: "int_array", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "AMFI Scheme Type IDs", description: "AMFI tp query IDs fetched during sync (1=Open Ended, 2=Close Ended, 3=Interval)." },
        user_agent: String = "Mozilla/5.0 (compatible; mf_tracker/1.0)".to_string() => { kind: "string", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "AMFI Fetch User-Agent", description: "HTTP User-Agent header sent to AMFI NAV download endpoints." },
        recent_runs_limit: i64 = 10 => { kind: "int", categories: &["AMFI NAV Sync", "System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Sync History Rows Shown", description: "Number of recent sync runs shown in Settings -> Maintenance.", min: 1.0, max: 200.0, unit: "rows" },
        search_limit: i64 = 50 => { kind: "int", categories: &["AMFI NAV Sync"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Scheme Search Max Results", description: "Maximum scheme search results returned per query.", min: 5.0, max: 500.0 },
        readonly_cache_kb: i64 = 16_000 => { kind: "int", categories: &["AMFI NAV Sync", "System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Read-Only SQLite Cache", description: "SQLite page cache size for read-only NAV connections.", min: 1000.0, unit: "KB" },
        rw_cache_kb: i64 = 32_000 => { kind: "int", categories: &["AMFI NAV Sync", "System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Read-Write SQLite Cache", description: "SQLite page cache size for the NAV writer connection.", min: 1000.0, unit: "KB" },
        sse_keepalive_secs: u64 = 25 => { kind: "int", categories: &["AMFI NAV Sync", "System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("NAV_SSE_KEEPALIVE_SECS"), label: "SSE Heartbeat Interval", description: "Keep-alive ping interval for /api/events live UI streams.", min: 5.0, max: 120.0, unit: "secs" },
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
        cfg
    }
}
