use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserAutoConfig {
    pub enabled: bool,
    pub dry_run: bool,
    pub mode: String,
    pub cdp_url: String,
    pub chromium_bin: String,
    pub chromium_args: Vec<String>,
    pub window_width: u32,
    pub window_height: u32,
    pub cdp_connect_timeout_secs: u64,
    pub page_timeout_secs: u64,
    pub page_render_wait_secs: u64,
    pub post_submit_wait_secs: u64,
    pub lookback_days: i64,
    pub min_from_date: String,
    pub request_ist_hour: u32,
    pub request_ist_minute: u32,
    pub poll_interval_secs: u64,
    pub post_request_sync_delay_secs: u64,
    pub cams_portal_url: String,
    pub statement_type_label: String,
    pub period_label: String,
    pub folio_listing_label: String,
    pub email_selectors: Vec<String>,
    pub pan_selectors: Vec<String>,
    pub password_selector: String,
    pub from_date_selectors: Vec<String>,
    pub to_date_selectors: Vec<String>,
    pub submit_button_regex: String,
}
impl Default for BrowserAutoConfig {
    fn default() -> Self {
        let host = concat!("www", ".", "camsonline", ".", "com");
        let to_vec = |a: &[&str]| a.iter().map(|s| (*s).to_string()).collect();
        Self {
            enabled: true,
            dry_run: false,
            mode: "none".to_string(),
            cdp_url: format!("http:{}{}{}:9222", "/", "/", "host.docker.internal"),
            chromium_bin: "/usr/bin/chromium-headless-shell".to_string(),
            chromium_args: to_vec(&[
                "--disable-dev-shm-usage",
                "--disable-blink-features=AutomationControlled",
                "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
            ]),
            window_width: 1280,
            window_height: 900,
            cdp_connect_timeout_secs: 6,
            page_timeout_secs: 30,
            page_render_wait_secs: 3,
            post_submit_wait_secs: 4,
            lookback_days: 365,
            min_from_date: "1970-01-01".to_string(),
            request_ist_hour: 8,
            request_ist_minute: 0,
            poll_interval_secs: 900,
            post_request_sync_delay_secs: 300,
            cams_portal_url: format!("{}{}{}/Investors/Statements/Consolidated-Account-Statement", "https:", "//", host),
            statement_type_label: "detailed".to_string(),
            period_label: "specific period".to_string(),
            folio_listing_label: "with zero balance".to_string(),
            email_selectors: to_vec(&["input[formcontrolname*=\"email\" i]", "input[name*=\"email\" i]", "input[type=\"email\"]", "input[placeholder*=\"Email\" i]"]),
            pan_selectors: to_vec(&["input[formcontrolname*=\"pan\" i]", "input[name*=\"pan\" i]", "input[placeholder*=\"PAN\" i]"]),
            password_selector: "input[type=\"password\"]".to_string(),
            from_date_selectors: to_vec(&["input[formcontrolname*=\"from\" i]", "input[placeholder*=\"From\" i]"]),
            to_date_selectors: to_vec(&["input[formcontrolname*=\"to\" i]", "input[placeholder*=\"To\" i]"]),
            submit_button_regex: "submit".to_string(),
        }
    }
}

impl BrowserAutoConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("browser_auto");
        if let Ok(v) = env::var("BROWSER_AUTO_ENABLED") {
            let t = v.trim();
            if !t.is_empty() { cfg.enabled = t.eq_ignore_ascii_case("true"); }
        }
        if let Ok(v) = env::var("BROWSER_DRY_RUN") {
            let t = v.trim();
            if !t.is_empty() { cfg.dry_run = t.eq_ignore_ascii_case("true"); }
        }
        if let Some(v) = env::var("BROWSER_MODE").ok().filter(|s| !s.trim().is_empty()) { cfg.mode = v.trim().to_lowercase(); }
        if let Some(v) = env::var("BROWSER_CDP_URL").ok().filter(|s| !s.trim().is_empty()) { cfg.cdp_url = v.trim().to_string(); }
        if let Some(v) = env::var("BROWSER_CHROMIUM_BIN").ok().filter(|s| !s.trim().is_empty()) { cfg.chromium_bin = v.trim().to_string(); }
        if let Some(v) = env::var("BROWSER_CDP_TIMEOUT_SECS").ok().and_then(|s| s.parse().ok()) { cfg.cdp_connect_timeout_secs = v; }
        if let Some(v) = env::var("BROWSER_PAGE_TIMEOUT_SECS").ok().and_then(|s| s.parse().ok()) { cfg.page_timeout_secs = v; }
        if let Some(v) = env::var("BROWSER_RENDER_WAIT_SECS").ok().and_then(|s| s.parse().ok()) { cfg.page_render_wait_secs = v; }
        if let Some(v) = env::var("BROWSER_SUBMIT_WAIT_SECS").ok().and_then(|s| s.parse().ok()) { cfg.post_submit_wait_secs = v; }
        if let Some(v) = env::var("BROWSER_CAS_LOOKBACK_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.lookback_days = v; }
        if let Some(v) = env::var("BROWSER_MIN_FROM_DATE").ok().filter(|s| !s.trim().is_empty()) { cfg.min_from_date = v.trim().to_string(); }
        if let Some(v) = env::var("BROWSER_REQUEST_IST_HOUR").ok().and_then(|s| s.parse::<u32>().ok()).filter(|&h| h < 24) { cfg.request_ist_hour = v; }
        if let Some(v) = env::var("BROWSER_REQUEST_IST_MINUTE").ok().and_then(|s| s.parse::<u32>().ok()).filter(|&m| m < 60) { cfg.request_ist_minute = v; }
        if let Some(v) = env::var("BROWSER_POLL_INTERVAL_SECS").ok().and_then(|s| s.parse().ok()) { cfg.poll_interval_secs = v; }
        if let Some(v) = env::var("BROWSER_POST_REQUEST_DELAY_SECS").ok().and_then(|s| s.parse().ok()) { cfg.post_request_sync_delay_secs = v; }
        if let Some(v) = env::var("BROWSER_CAMS_PORTAL_URL").ok().filter(|s| !s.trim().is_empty()) { cfg.cams_portal_url = v.trim().to_string(); }
        cfg
    }

    pub fn has_browser_backend(&self) -> bool {
        matches!(self.mode.trim().to_lowercase().as_str(), "container" | "host" | "bundled")
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled && self.has_browser_backend()
    }
}
