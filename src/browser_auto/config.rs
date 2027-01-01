use std::env;

crate::define_module_config! {
    module: "browser_auto",
    title: "Browser CAS Portal Automation",
    description: "Headless Chromium / CDP automation for requesting CAMS CAS statements.",
    struct BrowserAutoConfig {
        enabled: bool = true => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "primary", tier: "regular", hot_reload: true, env: Some("BROWSER_AUTO_ENABLED"), label: "Enable Browser Automation", description: "Master server toggle for automated CAMS CAS portal requests." },
        mode: String = "none".to_string() => { kind: "select", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("BROWSER_MODE"), label: "Browser Backend Mode", description: "Browser driver mode: none (disabled), container, host, or bundled.", options: &["none", "container", "host", "bundled"] },
        dry_run: bool = false => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("BROWSER_DRY_RUN"), label: "Dry Run (Save Screenshot Only)", description: "Fill the CAMS portal form and save cams_dry_run.png without clicking Submit." },
        cdp_url: String = format!("http:{}{}{}:9222", "/", "/", "host.docker.internal") => { kind: "string", categories: &["CAMS & Browser Automation"], group: "child_cdp", tier: "regular", hot_reload: true, env: Some("BROWSER_CDP_URL"), label: "Remote CDP URL (container / host)", description: "Chrome DevTools Protocol endpoint URL used in container or host mode." },
        chromium_bin: String = "/usr/bin/chromium-headless-shell".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "child_bundled", tier: "regular", hot_reload: true, env: Some("BROWSER_CHROMIUM_BIN"), label: "Bundled Chromium Binary Path", description: "Local headless Chromium binary path used when mode is bundled." },
        lookback_days: i64 = 365 => { kind: "int", categories: &["CAMS & Browser Automation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_CAS_LOOKBACK_DAYS"), label: "Default CAS Lookback", description: "Default statement lookback window when From Date is omitted.", min: 1.0, max: 36500.0, unit: "days" },
        min_from_date: String = "1970-01-01".to_string() => { kind: "string", categories: &["CAMS & Browser Automation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_MIN_FROM_DATE"), label: "Minimum Allowed From Date", description: "Earliest selectable From Date (YYYY-MM-DD) for manual CAS requests.", example: "1970-01-01" },
        request_ist_hour: u32 = 8 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_REQUEST_IST_HOUR"), label: "Scheduled Request Hour (TZ)", description: "Preferred hour (0-23 in configured TZ) for scheduled CAMS CAS requests.", min: 0.0, max: 23.0 },
        request_ist_minute: u32 = 0 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_REQUEST_IST_MINUTE"), label: "Scheduled Request Minute (TZ)", description: "Preferred minute (0-59) for scheduled CAMS CAS requests.", min: 0.0, max: 59.0 },
        poll_interval_secs: u64 = 900 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_POLL_INTERVAL_SECS"), label: "Scheduler Poll Interval", description: "Interval between background CAS schedule checks.", min: 30.0, max: 86400.0, unit: "secs" },
        post_request_sync_delay_secs: u64 = 300 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_POST_REQUEST_DELAY_SECS"), label: "Post-Submit IMAP Delay", description: "Delay before scanning IMAP inbox after submitting a CAS request.", min: 15.0, max: 3600.0, unit: "secs" },
        chromium_args: Vec<String> = vec!["--disable-dev-shm-usage".into(), "--disable-blink-features=AutomationControlled".into(), "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Chromium Launch Flags", description: "CLI flags passed when launching bundled headless Chromium." },
        cams_portal_url: String = format!("{}{}{}/Investors/Statements/Consolidated-Account-Statement", "https:", "//", concat!("www", ".", "camsonline", ".", "com")) => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_CAMS_PORTAL_URL"), label: "CAMS CAS Portal URL", description: "Target CAMS Consolidated Account Statement request URL." },
        cdp_connect_timeout_secs: u64 = 6 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_CDP_TIMEOUT_SECS"), label: "CDP Connect Timeout", description: "Timeout when connecting to a remote CDP browser.", min: 1.0, max: 60.0, unit: "secs" },
        page_timeout_secs: u64 = 30 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_PAGE_TIMEOUT_SECS"), label: "Page Load Timeout", description: "Maximum navigation timeout for the CAMS portal page.", min: 5.0, max: 180.0, unit: "secs" },
        page_render_wait_secs: u64 = 3 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_RENDER_WAIT_SECS"), label: "SPA Render Wait", description: "Wait time after navigation for Angular controls to render.", min: 1.0, max: 30.0, unit: "secs" },
        post_submit_wait_secs: u64 = 4 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_SUBMIT_WAIT_SECS"), label: "Post-Submit Wait", description: "Wait time after clicking Submit to capture portal feedback.", min: 1.0, max: 30.0, unit: "secs" },
        window_width: u32 = 1280 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Viewport Width", description: "Headless browser viewport width.", min: 640.0, max: 3840.0, unit: "px" },
        window_height: u32 = 900 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Viewport Height", description: "Headless browser viewport height.", min: 480.0, max: 2160.0, unit: "px" },
        statement_type_label: String = "detailed".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Statement Type Radio Label", description: "Label substring matched when selecting Detailed statement radio button." },
        period_label: String = "specific period".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Period Radio Label", description: "Label substring matched when selecting Specific Period radio button." },
        folio_listing_label: String = "with zero balance".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Folio Listing Radio Label", description: "Label substring matched when selecting With Zero Balance Folios radio button." },
        email_selectors: Vec<String> = vec!["input[formcontrolname*=\"email\" i]".into(), "input[name*=\"email\" i]".into(), "input[type=\"email\"]".into(), "input[placeholder*=\"Email\" i]".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Email Input CSS Selectors", description: "Ordered CSS selectors tried for the CAMS email input field." },
        pan_selectors: Vec<String> = vec!["input[formcontrolname*=\"pan\" i]".into(), "input[name*=\"pan\" i]".into(), "input[placeholder*=\"PAN\" i]".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "PAN Input CSS Selectors", description: "Ordered CSS selectors tried for the CAMS PAN input field." },
        password_selector: String = "input[type=\"password\"]".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Password Input CSS Selector", description: "CSS selector used to populate PDF password and confirm password inputs." },
        from_date_selectors: Vec<String> = vec!["input[formcontrolname*=\"from\" i]".into(), "input[placeholder*=\"From\" i]".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "From-Date CSS Selectors", description: "Ordered CSS selectors tried for the statement From Date input." },
        to_date_selectors: Vec<String> = vec!["input[formcontrolname*=\"to\" i]".into(), "input[placeholder*=\"To\" i]".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "To-Date CSS Selectors", description: "Ordered CSS selectors tried for the statement To Date input." }, 
        submit_button_regex: String = "submit".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Submit Button Regex", description: "Case-insensitive regex matched against button text to submit the CAMS form." },
    }
}

impl BrowserAutoConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("browser_auto");
        if let Ok(v) = env::var("BROWSER_AUTO_ENABLED") {
            let t = v.trim();
            if !t.is_empty() {
                cfg.enabled = t.eq_ignore_ascii_case("true");
            }
        }
        if let Ok(v) = env::var("BROWSER_DRY_RUN") {
            let t = v.trim();
            if !t.is_empty() {
                cfg.dry_run = t.eq_ignore_ascii_case("true");
            }
        }
        if let Some(v) = env::var("BROWSER_MODE")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            cfg.mode = v.trim().to_lowercase();
        }
        if let Some(v) = env::var("BROWSER_CDP_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            cfg.cdp_url = v.trim().to_string();
        }
        if let Some(v) = env::var("BROWSER_CHROMIUM_BIN")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            cfg.chromium_bin = v.trim().to_string();
        }
        if let Some(v) = env::var("BROWSER_CDP_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.cdp_connect_timeout_secs = v;
        }
        if let Some(v) = env::var("BROWSER_PAGE_TIMEOUT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.page_timeout_secs = v;
        }
        if let Some(v) = env::var("BROWSER_RENDER_WAIT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.page_render_wait_secs = v;
        }
        if let Some(v) = env::var("BROWSER_SUBMIT_WAIT_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.post_submit_wait_secs = v;
        }
        if let Some(v) = env::var("BROWSER_CAS_LOOKBACK_DAYS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.lookback_days = v;
        }
        if let Some(v) = env::var("BROWSER_MIN_FROM_DATE")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            cfg.min_from_date = v.trim().to_string();
        }
        if let Some(v) = env::var("BROWSER_REQUEST_IST_HOUR")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&h| h < 24)
        {
            cfg.request_ist_hour = v;
        }
        if let Some(v) = env::var("BROWSER_REQUEST_IST_MINUTE")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&m| m < 60)
        {
            cfg.request_ist_minute = v;
        }
        if let Some(v) = env::var("BROWSER_POLL_INTERVAL_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.poll_interval_secs = v;
        }
        if let Some(v) = env::var("BROWSER_POST_REQUEST_DELAY_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
        {
            cfg.post_request_sync_delay_secs = v;
        }
        if let Some(v) = env::var("BROWSER_CAMS_PORTAL_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
        {
            cfg.cams_portal_url = v.trim().to_string();
        }
        cfg
    }

    pub fn has_browser_backend(&self) -> bool {
        matches!(
            self.mode.trim().to_lowercase().as_str(),
            "container" | "host" | "bundled"
        )
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled && self.has_browser_backend()
    }
}
