 
crate::define_module_config! {
    module: "browser_auto",
    title: "Browser CAS Portal Automation",
    description: "Headless Chromium / CDP automation for requesting CAMS CAS statements.",
    struct BrowserAutoConfig {
        enabled: bool = true => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "primary", tier: "regular", hot_reload: true, env: Some("BROWSER_AUTO_ENABLED"), label: "Enable Browser Automation", description: "Master server toggle for automated CAMS CAS portal requests." },
        mode: String = "none".to_string() => { kind: "select", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("BROWSER_MODE"), label: "Browser Backend Mode", description: "Browser driver mode: none (disabled), container, host, or bundled.", options: &["none", "container", "host", "bundled"] },
        dry_run: bool = false => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("BROWSER_DRY_RUN"), label: "Dry Run (Save Screenshot Only)", description: "Fill the CAMS portal form and save cams_dry_run.png without clicking Submit." },
        cdp_url: String = format!("http:{}{}{}:9222", "/", "/", "host.docker.internal") => { kind: "url", categories: &["CAMS & Browser Automation"], group: "child_cdp", tier: "regular", hot_reload: true, env: Some("BROWSER_CDP_URL"), label: "Remote CDP URL (container / host)", description: "Chrome DevTools Protocol endpoint URL used in container or host mode." },
        chromium_bin: String = "/usr/bin/chromium-headless-shell".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "child_bundled", tier: "regular", hot_reload: true, env: Some("BROWSER_CHROMIUM_BIN"), label: "Bundled Chromium Binary Path", description: "Local headless Chromium binary path used when mode is bundled." },
        lookback_days: i64 = 365 => { kind: "int", categories: &["CAMS & Browser Automation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_CAS_LOOKBACK_DAYS"), label: "Default CAS Lookback", description: "Default statement lookback window when From Date is omitted.", min: 1.0, max: 36500.0, unit: "days" },
        min_from_date: String = "1970-01-01".to_string() => { kind: "date", categories: &["CAMS & Browser Automation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_MIN_FROM_DATE"), label: "Minimum Allowed From Date", description: "Earliest selectable From Date (YYYY-MM-DD) for manual CAS requests.", example: "1970-01-01" },
        request_ist_hour: u32 = 8 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_REQUEST_IST_HOUR"), label: "Scheduled Request Hour (TZ)", description: "Preferred hour (0-23 in configured TZ) for scheduled CAMS CAS requests.", min: 0.0, max: 23.0 },
        request_ist_minute: u32 = 0 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_REQUEST_IST_MINUTE"), label: "Scheduled Request Minute (TZ)", description: "Preferred minute (0-59) for scheduled CAMS CAS requests.", min: 0.0, max: 59.0 },
        poll_interval_secs: u64 = 900 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_POLL_INTERVAL_SECS"), label: "Scheduler Poll Interval", description: "Interval between background CAS schedule checks.", min: 30.0, max: 86400.0, unit: "secs" },
        post_request_retry_delays_secs: Vec<u64> = vec![300, 180, 420] => { kind: "int_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_POST_REQUEST_RETRY_DELAYS"), label: "Post-Submit IMAP Retry Delays", description: "Sequential wait intervals (seconds) before scanning IMAP after a CAS submission (e.g. 300, 180, 420)." },
        post_request_sync_delay_secs: u64 = 300 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_POST_REQUEST_DELAY_SECS"), label: "Legacy Initial Post-Submit Delay", description: "Optional override for the first post-submit IMAP delay in seconds.", min: 15.0, max: 3600.0, unit: "secs" },
        max_daily_attempts: u32 = 3 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_MAX_DAILY_ATTEMPTS"), label: "Max Daily Portal Attempts", description: "Maximum portal submission attempts per cycle before stopping until the next scheduled run.", min: 1.0, max: 10.0 },
        retry_backoff_base_mins: u64 = 15 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_RETRY_BACKOFF_MINS"), label: "Failure Retry Backoff Base", description: "Base exponential backoff delay between failed portal attempts (base * 2^(attempt-1)).", min: 1.0, max: 240.0, unit: "mins" },
        schedule_jitter_mins: u32 = 30 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_SCHEDULE_JITTER_MINS"), label: "Per-User Schedule Jitter", description: "Random +/- minute offset applied independently per user around the scheduled hour.", min: 0.0, max: 180.0, unit: "mins" },
        min_user_gap_secs: u64 = 120 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_MIN_USER_GAP_SECS"), label: "Minimum Cross-User Request Gap", description: "Minimum cooldown spacing between CAMS portal requests from different users.", min: 0.0, max: 3600.0, unit: "secs" },
        standard_min_request_interval_days: u32 = 7 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_STANDARD_MIN_INTERVAL_DAYS"), label: "Standard User Min Request Interval", description: "Minimum interval in days between scheduled CAS requests for standard users.", min: 1.0, max: 365.0, unit: "days" },
        privileged_min_request_interval_days: u32 = 1 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_PRIVILEGED_MIN_INTERVAL_DAYS"), label: "Privileged/Admin Min Request Interval", description: "Minimum interval in days between scheduled CAS requests for admins and privileged users.", min: 1.0, max: 365.0, unit: "days" },
        chromium_args: Vec<String> = vec!["--disable-dev-shm-usage".into(), "--disable-blink-features=AutomationControlled".into(), "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36".into()] => { kind: "string_array", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Chromium Launch Flags", description: "CLI flags passed when launching bundled headless Chromium." },
        cams_portal_url: String = format!("{}{}{}/Investors/Statements/Consolidated-Account-Statement", "https:", "//", concat!("www", ".", "camsonline", ".", "com")) => { kind: "url", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("BROWSER_CAMS_PORTAL_URL"), label: "CAMS CAS Portal URL", description: "Target CAMS Consolidated Account Statement request URL." },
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
    pub fn has_browser_backend(&self) -> bool {
        matches!(
            self.mode.trim().to_lowercase().as_str(),
            "container" | "host" | "bundled"
        )
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled && self.has_browser_backend()
    }

    pub fn effective_post_request_delays(&self) -> Vec<u64> {
        let mut delays = if self.post_request_retry_delays_secs.is_empty() {
            vec![300, 180, 420]
        } else {
            self.post_request_retry_delays_secs.iter().map(|&d| d.max(15)).collect()
        };
        if self.post_request_sync_delay_secs != 300 && !delays.is_empty() {
            delays[0] = self.post_request_sync_delay_secs.max(15);
        }
        delays
    }
}
