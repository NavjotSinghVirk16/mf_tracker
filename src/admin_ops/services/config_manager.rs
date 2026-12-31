use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{env, fs, path::PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct ConfigFieldMeta {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub group: &'static str,
    pub env_var: Option<&'static str>,
    pub env_locked: bool,
    pub env_value: Option<String>,
    pub value: Value,
    pub default_value: Value,
}
#[derive(Debug, Clone, Serialize)]
pub struct ModuleConfigSection {
    pub module: &'static str,
    pub title: &'static str,
    pub file_name: String,
    pub description: &'static str,
    pub diagnostics: Vec<String>,
    pub fields: Vec<ConfigFieldMeta>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateModuleConfigRequest {
    pub values: Map<String, Value>,
}

fn config_dir() -> PathBuf {
    crate::config_loader::resolve_config_dir()
}
fn env_override_str(var_opt: Option<&'static str>) -> Option<String> {
    env::var(var_opt?).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

type FieldSpec = (&'static str, &'static str, &'static str, &'static str, Option<&'static str>);

fn module_specs() -> Vec<(&'static str, &'static str, &'static str, Vec<FieldSpec>)> {
    vec![
        ("auth", "Authentication & Vault Security", "User signups, session lifetime, and password rules.", vec![
            ("allow_registration", "Allow New User Registration", "bool", "primary", Some("AUTH_ALLOW_REGISTRATION")),
            ("session_ttl_hours", "Session TTL (Hours)", "int", "advanced", Some("AUTH_SESSION_TTL_HOURS")),
            ("min_password_length", "Minimum Password Length", "int", "advanced", Some("AUTH_MIN_PASSWORD_LEN")),
            ("max_share_search_results", "Max Share Search Results", "int", "advanced", Some("AUTH_MAX_SHARE_SEARCH")),
            ("session_cookie_name", "Session Cookie Name", "string", "advanced", Some("AUTH_COOKIE_NAME")),
            ("default_hitl_reversal_level", "Default Reversal HITL Level (always/high/medium/low)", "string", "advanced", Some("AUTH_DEFAULT_HITL_LEVEL")),
            ("max_user_id_length", "Max User ID Length", "int", "advanced", None),
            ("max_display_name_length", "Max Display Name Length", "int", "advanced", None),
            ("max_email_length", "Max Email Length", "int", "advanced", None),
            ("allowed_user_id_symbols", "Allowed User ID Symbols", "string", "advanced", None),
        ]),
        ("browser_auto", "Browser CAS Portal Automation", "Headless Chromium / CDP automation for requesting CAMS CAS statements.", vec![
            ("enabled", "Enable Browser Automation", "bool", "primary", Some("BROWSER_AUTO_ENABLED")),
            ("mode", "Browser Backend Mode", "mode_select", "child", Some("BROWSER_MODE")),
            ("dry_run", "Dry Run (Save Screenshot Only)", "bool", "child", Some("BROWSER_DRY_RUN")),
            ("cdp_url", "Remote CDP URL (container / host)", "string", "child_cdp", Some("BROWSER_CDP_URL")),
            ("chromium_bin", "Bundled Chromium Binary Path", "string", "child_bundled", Some("BROWSER_CHROMIUM_BIN")),
            ("lookback_days", "Default CAS Lookback (Days)", "int", "advanced", Some("BROWSER_CAS_LOOKBACK_DAYS")),
            ("request_ist_hour", "Scheduled Request Hour (IST)", "int", "advanced", Some("BROWSER_REQUEST_IST_HOUR")),
            ("request_ist_minute", "Scheduled Request Minute (IST)", "int", "advanced", Some("BROWSER_REQUEST_IST_MINUTE")),
            ("poll_interval_secs", "Scheduler Poll Interval (Secs)", "int", "advanced", Some("BROWSER_POLL_INTERVAL_SECS")),
            ("post_request_sync_delay_secs", "Post-Submit IMAP Delay (Secs)", "int", "advanced", Some("BROWSER_POST_REQUEST_DELAY_SECS")),
            ("chromium_args", "Chromium Launch Flags", "string_array", "advanced", None),
            ("cams_portal_url", "CAMS CAS Portal URL", "string", "advanced", Some("BROWSER_CAMS_PORTAL_URL")),
            ("cdp_connect_timeout_secs", "CDP Connect Timeout (Secs)", "int", "advanced", Some("BROWSER_CDP_TIMEOUT_SECS")),
            ("page_timeout_secs", "Page Load Timeout (Secs)", "int", "advanced", Some("BROWSER_PAGE_TIMEOUT_SECS")),
            ("page_render_wait_secs", "SPA Render Wait (Secs)", "int", "advanced", Some("BROWSER_RENDER_WAIT_SECS")),
            ("post_submit_wait_secs", "Post-Submit Wait (Secs)", "int", "advanced", Some("BROWSER_SUBMIT_WAIT_SECS")),
            ("window_width", "Viewport Width (px)", "int", "advanced", None),
            ("window_height", "Viewport Height (px)", "int", "advanced", None),
            ("statement_type_label", "Statement Type Radio Label", "string", "advanced", None),
            ("period_label", "Period Radio Label", "string", "advanced", None),
            ("folio_listing_label", "Folio Listing Radio Label", "string", "advanced", None),
            ("email_selectors", "Email Input CSS Selectors", "string_array", "advanced", None),
            ("pan_selectors", "PAN Input CSS Selectors", "string_array", "advanced", None),
            ("password_selector", "Password Input CSS Selector", "string", "advanced", None),
            ("from_date_selectors", "From-Date CSS Selectors", "string_array", "advanced", None),
            ("to_date_selectors", "To-Date CSS Selectors", "string_array", "advanced", None),
            ("submit_button_regex", "Submit Button Regex", "string", "advanced", None),
        ]),
        ("cams_automation", "CAMS IMAP Mailback Automation", "Background email poller that fetches and imports CAS PDFs.", vec![
            ("enabled", "Enable Background IMAP Polling", "bool", "primary", Some("CAMS_AUTO_ENABLED")),
            ("unseen_only", "Scan Unread Emails Only", "bool", "child", Some("CAMS_IMAP_UNSEEN_ONLY")),
            ("dry_run_no_mark_seen", "Dry Run (Do Not Mark Seen)", "bool", "child", Some("CAMS_IMAP_DRY_RUN")),
            ("imap_host", "Default IMAP Host", "string", "advanced", Some("CAMS_IMAP_HOST")),
            ("imap_port", "Default IMAP Port", "int", "advanced", Some("CAMS_IMAP_PORT")),
            ("imap_mailbox", "Default Mailbox Folder", "string", "advanced", Some("CAMS_IMAP_MAILBOX")),
            ("sender_filter", "CAMS Sender Filter", "string", "advanced", Some("CAMS_IMAP_SENDER")),
            ("max_emails_to_fetch", "Max Emails per Scan", "int", "advanced", Some("CAMS_MAX_EMAILS")),
            ("poll_interval_secs", "Background Poll Interval (Secs)", "int", "advanced", Some("CAMS_POLL_INTERVAL_SECS")),
            ("imap_timeout_secs", "IMAP Socket Timeout (Secs)", "int", "advanced", Some("CAMS_IMAP_TIMEOUT_SECS")),
            ("subject_filter", "Subject Filter (Optional)", "string", "advanced", Some("CAMS_IMAP_SUBJECT")),
            ("default_attachment_name", "Fallback Attachment Filename", "string", "advanced", Some("CAMS_DEFAULT_ATTACHMENT")),
        ]),
        ("portfolio", "Portfolio, FIFO & Capital Gains", "Indian tax rules (Sec 111A/112A/50AA), XIRR solver, and Excel export.", vec![
            ("default_sec_112a_limit", "Annual Sec 112A LTCG Limit (₹)", "float", "primary", Some("PORTFOLIO_SEC_112A_LIMIT")),
            ("equity_ltcg_months", "Equity LTCG Holding (Months)", "int", "primary", Some("PORTFOLIO_EQUITY_LTCG_MONTHS")),
            ("debt_cutoff_date", "Sec 50AA Debt Cutoff Date", "string", "advanced", None),
            ("ltcg_reform_date", "Budget 2024 LTCG Reform Date", "string", "advanced", None),
            ("post_reform_ltcg_months", "Post-Reform LTCG Holding (Months)", "int", "advanced", None),
            ("legacy_ltcg_months", "Legacy LTCG Holding (Months)", "int", "advanced", None),
            ("default_tx_days", "Default Ledger Lookback (Days)", "int", "advanced", Some("PORTFOLIO_DEFAULT_TX_DAYS")),
            ("xlsx_sheet_name", "Excel Export Sheet Name", "string", "advanced", Some("PORTFOLIO_XLSX_SHEET")),
            ("reversal_match_window_days", "Bounced SIP Match Window (Days)", "int", "advanced", Some("PORTFOLIO_REVERSAL_DAYS")),
            ("reversal_unit_tolerance", "Reversal Unit Match Tolerance", "float", "advanced", Some("PORTFOLIO_REVERSAL_UNIT_TOL")),
            ("reversal_amount_tolerance", "Reversal Amount Match Tolerance (₹)", "float", "advanced", Some("PORTFOLIO_REVERSAL_AMT_TOL")),
            ("active_units_epsilon", "Active Holding Epsilon (Units)", "float", "advanced", Some("PORTFOLIO_ACTIVE_EPSILON")),
            ("xirr_max_iters", "XIRR Solver Max Iterations", "int", "advanced", Some("PORTFOLIO_XIRR_MAX_ITERS")),
            ("xirr_initial_guesses", "XIRR Solver Initial Guesses", "float_array", "advanced", None),
            ("reversal_keywords", "Reversal / Bounce Keywords", "string_array", "advanced", Some("PORTFOLIO_REVERSAL_KEYWORDS")),
        ]),
        ("nav_sync", "AMFI NAV Sync & 100-Day Lifecycle", "Rolling sweep window, IST sync schedule, and scheme closure thresholds.", vec![
            ("rolling_window_days", "Rolling Sweep Window (Days)", "int", "advanced", Some("NAV_ROLLING_WINDOW_DAYS")),
            ("default_seed_date", "Empty DB Historical Seed Date", "string", "advanced", Some("NAV_DEFAULT_SEED_DATE")),
            ("morning_ist_hour", "Morning Sync Hour (IST)", "int", "advanced", None),
            ("morning_ist_minute", "Morning Sync Minute (IST)", "int", "advanced", None),
            ("night_ist_hour", "Night Sync Hour (IST)", "int", "advanced", None),
            ("night_ist_minute", "Night Sync Minute (IST)", "int", "advanced", None),
            ("stale_days_threshold", "Held Scheme Stale Alert (Days)", "int", "advanced", Some("NAV_STALE_DAYS")),
            ("lifecycle_closed_days", "Scheme Closure Grace (Days)", "int", "advanced", Some("NAV_CLOSED_DAYS")),
            ("min_rows_for_lifecycle_update", "Min Rows for Lifecycle Check", "int", "advanced", Some("NAV_MIN_LIFECYCLE_ROWS")),
            ("http_timeout_secs", "AMFI HTTP Timeout (Secs)", "int", "advanced", Some("NAV_HTTP_TIMEOUT_SECS")),
            ("max_retries", "AMFI Max Retry Attempts", "int", "advanced", Some("NAV_MAX_RETRIES")),
            ("retry_backoff_base_secs", "Retry Backoff Base (Secs)", "int", "advanced", Some("NAV_RETRY_BACKOFF_SECS")),
            ("chunk_delay_ms", "Delay Between Chunks (ms)", "int", "advanced", Some("NAV_CHUNK_DELAY_MS")),
            ("scheme_types", "AMFI Scheme Type IDs", "int_array", "advanced", None),
            ("user_agent", "AMFI Fetch User-Agent", "string", "advanced", None),
            ("recent_runs_limit", "Sync History Rows Shown", "int", "advanced", None),
            ("search_limit", "Scheme Search Max Results", "int", "advanced", None),
            ("readonly_cache_kb", "Read-Only SQLite Cache (KB)", "int", "advanced", None),
            ("rw_cache_kb", "Read-Write SQLite Cache (KB)", "int", "advanced", None),
            ("sse_keepalive_secs", "SSE Heartbeat Interval (Secs)", "int", "advanced", Some("NAV_SSE_KEEPALIVE_SECS")),
            ("isin_stitch_max_nav_jump_ratio", "Multi-Scheme ISIN Stitch Max NAV Ratio", "float", "advanced", Some("NAV_ISIN_STITCH_MAX_RATIO")),
        ]),
        ("ai_assistant", "Gemini AI Assistant", "Server fallback Gemini API key, primary/fallback models, and retry settings.", vec![
            ("allow_server_key_fallback", "Allow Server Key Fallback for Users", "bool", "primary", Some("AI_ALLOW_SERVER_FALLBACK")),
            ("gemini_api_key", "Server Fallback Gemini API Key", "string", "primary", Some("AI_GEMINI_API_KEY")),
            ("gemini_model", "Primary Gemini Model ID", "string", "advanced", Some("AI_GEMINI_MODEL")),
            ("fallback_models", "Fallback Gemini Models (on 503 Overload)", "string_array", "advanced", None),
            ("http_timeout_secs", "Gemini HTTP Timeout (Secs)", "int", "advanced", None),
            ("max_retries", "Max Retry Attempts per Model", "int", "advanced", None),
            ("retry_backoff_base_secs", "Retry Backoff Base (Secs)", "int", "advanced", None),
        ]),
        ("cas_ingest", "CAS PDF Ingestion & Reconciliation", "Upload size limits, casparser binary path, statutory tax slabs, and category keywords.", vec![
            ("max_upload_mb", "Max CAS PDF Upload Size (MB)", "int", "advanced", Some("CAS_MAX_UPLOAD_MB")),
            ("casparser_bin", "casparser CLI Binary Path", "string", "advanced", Some("CASPARSER_BIN")),
            ("history_limit", "Import History Rows Shown", "int", "advanced", Some("CAS_HISTORY_LIMIT")),
            ("reconciliation_tolerance", "Unit Reconciliation Tolerance", "float", "advanced", Some("CAS_RECONCILE_TOLERANCE")),
            ("stamp_duty_tolerance", "Stamp Duty Match Tolerance (₹)", "float", "advanced", Some("CAS_STAMP_DUTY_TOLERANCE")),
            ("stt_tolerance", "STT Match Tolerance (₹)", "float", "advanced", Some("CAS_STT_TOLERANCE")),
            ("stamp_duty_rates", "Stamp Duty Rate Slabs (JSON)", "json_array", "advanced", Some("CAS_STAMP_DUTY_RATES")),
            ("stt_rates", "STT Rate Slabs (JSON)", "json_array", "advanced", Some("CAS_STT_RATES")),
            ("equity_keywords", "Equity Category Keywords", "string_array", "advanced", None),
            ("debt_keywords", "Debt Category Keywords", "string_array", "advanced", None),
            ("hybrid_keywords", "Hybrid Category Keywords", "string_array", "advanced", None),
            ("date_formats", "Accepted CAS Date Formats", "string_array", "advanced", None),
        ]),
        ("admin_ops", "Admin Console & Runtime Logging", "Hot-reload backend RUST_LOG verbosity, browser console logs, and SQL row cap.", vec![
            ("max_sql_rows", "Max SQL Console Result Rows", "int", "advanced", Some("ADMIN_MAX_SQL_ROWS")),
            ("default_log_filter", "Startup Default RUST_LOG Directive", "string", "advanced", Some("RUST_LOG")),
        ]),
    ]
}
fn build_diagnostics(module: &str, merged: &Map<String, Value>) -> Vec<String> {
    let mut notes = Vec::new();
    if module == "browser_auto" {
        let env_en = env_override_str(Some("BROWSER_AUTO_ENABLED"));
        let en = env_en.as_ref().map(|v| v.eq_ignore_ascii_case("true")).unwrap_or_else(|| merged.get("enabled").and_then(Value::as_bool).unwrap_or(false));
        let mode = env_override_str(Some("BROWSER_MODE")).map(|v| v.to_lowercase()).unwrap_or_else(|| merged.get("mode").and_then(Value::as_str).unwrap_or("none").to_lowercase());
        let bin = env_override_str(Some("BROWSER_CHROMIUM_BIN")).unwrap_or_else(|| merged.get("chromium_bin").and_then(Value::as_str).unwrap_or("/usr/bin/chromium-headless-shell").to_string());
        if !en && env_en.is_some() { notes.push("Browser automation is hard-locked OFF by .env (BROWSER_AUTO_ENABLED=false).".into()); }
        if !matches!(mode.as_str(), "container" | "host" | "bundled") {
            notes.push("BROWSER_MODE is 'none': the Request New CAS button stays hidden in the UI until mode is set to container, host, or bundled.".into());
        } else if mode == "bundled" && !std::path::Path::new(&bin).exists() {
            notes.push(format!("Bundled mode selected, but binary '{bin}' was not found in this container (rebuild with INSTALL_CHROMIUM=true)."));
        }
    } else if module == "cams_automation" {
        let env_en = env_override_str(Some("CAMS_AUTO_ENABLED"));
        let en = env_en.as_ref().map(|v| v.eq_ignore_ascii_case("true")).unwrap_or_else(|| merged.get("enabled").and_then(Value::as_bool).unwrap_or(true));
        if !en && env_en.is_some() { notes.push("Background IMAP polling is hard-locked OFF by .env (CAMS_AUTO_ENABLED=false).".into()); }
    }
    notes
}
pub fn list_all_module_configs() -> Result<Vec<ModuleConfigSection>, String> {
    let dir = config_dir();
    let mut sections = Vec::new();
    for (module, title, desc, specs) in module_specs() {
        let defaults = crate::config_loader::default_module_json(module)?;
        let mut merged = defaults.clone();
        if let Ok(raw) = fs::read_to_string(dir.join(format!("{module}.json")))
            && let Ok(Value::Object(disk_map)) = serde_json::from_str::<Value>(&raw)
        {
            for (k, v) in disk_map { merged.insert(k, v); }
        }
        let diagnostics = build_diagnostics(module, &merged);
        let fields = specs.into_iter().map(|(key, label, kind, group, env_var)| {
            let env_val = env_override_str(env_var);
            let def_v = defaults.get(key).cloned().unwrap_or(Value::Null);
            let cur_v = merged.get(key).cloned().unwrap_or_else(|| def_v.clone());
            ConfigFieldMeta { key, label, kind, group, env_var, env_locked: env_val.is_some(), env_value: env_val, value: cur_v, default_value: def_v }
        }).collect();
        sections.push(ModuleConfigSection { module, title, file_name: format!("{module}.json"), description: desc, diagnostics, fields });
    }
    Ok(sections)
}
pub fn update_module_config(module: &str, updates: &Map<String, Value>) -> Result<ModuleConfigSection, String> {
    let specs_all = module_specs();
    let (_, _, _, specs) = specs_all.into_iter().find(|(m, _, _, _)| *m == module).ok_or_else(|| format!("Unknown config module '{module}'"))?;
    let dir = config_dir();
    let path = dir.join(format!("{module}.json"));
    let mut disk_map = fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_else(|| crate::config_loader::default_module_json(module).unwrap_or_default());
    for (k, new_val) in updates {
        let Some((_, _, kind, _, env_var)) = specs.iter().find(|(sk, _, _, _, _)| sk == k) else { return Err(format!("Unknown setting '{k}'")); };
        if let Some(ev) = env_var && env_override_str(Some(ev)).is_some() { return Err(format!("Setting '{k}' is locked by .env ({ev}); comment it out in .env to edit from UI.")); }
        let valid = match *kind {
            "bool" => new_val.is_boolean(), "int" => new_val.as_i64().is_some() || new_val.as_u64().is_some(), "float" => new_val.as_f64().is_some(),
            "string" | "mode_select" => new_val.is_string(), "string_array" => new_val.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            "int_array" => new_val.as_array().is_some_and(|a| a.iter().all(|x| x.as_i64().is_some())), "float_array" => new_val.as_array().is_some_and(|a| a.iter().all(|x| x.as_f64().is_some())),
            "json_array" => new_val.as_array().is_some_and(|a| a.iter().all(Value::is_object)),
            _ => false,
        };
        if !valid { return Err(format!("Invalid value type for '{k}' (expected {kind})")); }
        disk_map.insert(k.clone(), new_val.clone());
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating config directory: {e}"))?;
    fs::write(&path, serde_json::to_string_pretty(&Value::Object(disk_map)).map_err(|e| e.to_string())?).map_err(|e| format!("Failed writing {module}.json: {e}"))?;
    list_all_module_configs()?.into_iter().find(|s| s.module == module).ok_or_else(|| "Reload failed".into())
}
