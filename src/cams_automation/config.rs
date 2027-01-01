use std::env;

crate::define_module_config! {
    module: "cams_automation",
    title: "CAMS IMAP Mailback Automation",
    description: "Background email poller that fetches and imports CAS PDFs.",
    struct CamsAutoConfig {
        enabled: bool = true => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "primary", tier: "regular", hot_reload: true, env: Some("CAMS_AUTO_ENABLED"), label: "Enable Background IMAP Polling", description: "Master server toggle for scheduled background IMAP CAS inbox scans." },
        unseen_only: bool = true => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("CAMS_IMAP_UNSEEN_ONLY"), label: "Scan Unread Emails Only", description: "Default filter restricting IMAP searches to unread messages." },
        dry_run_no_mark_seen: bool = false => { kind: "bool", categories: &["CAMS & Browser Automation"], group: "child", tier: "regular", hot_reload: true, env: Some("CAMS_IMAP_DRY_RUN"), label: "Dry Run (Do Not Mark Seen)", description: "Process matching CAS attachments without flagging emails as read." },
        imap_host: String = concat!("imap", ".", "gmail.com").to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_HOST"), label: "Default IMAP Host", description: "Default TLS IMAP server hostname pre-filled for new user setups." },
        imap_port: u16 = 993 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_PORT"), label: "Default IMAP Port", description: "Default TLS IMAP port (typically 993).", min: 1.0, max: 65535.0 },
        imap_mailbox: String = "INBOX".to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_MAILBOX"), label: "Default Mailbox Folder", description: "Default mailbox folder scanned for CAS mailbacks." },
        sender_filter: String = concat!("donotreply@", "camsonline.com").to_string() => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_SENDER"), label: "CAMS Sender Filter", description: "FROM email address filter applied during IMAP UID SEARCH." },
        max_emails_to_fetch: usize = 1 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_MAX_EMAILS"), label: "Max Emails per Scan", description: "Default maximum newest CAS PDF emails processed per scan.", min: 1.0, max: 100.0 },
        poll_interval_secs: u64 = 900 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_POLL_INTERVAL_SECS"), label: "Background Poll Interval", description: "Sleep interval between background IMAP polling sweeps.", min: 30.0, max: 86400.0, unit: "secs" },
        imap_timeout_secs: u64 = 25 => { kind: "int", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_TIMEOUT_SECS"), label: "IMAP Socket Timeout", description: "TCP, TLS, and login timeout for IMAP connections.", min: 5.0, max: 300.0, unit: "secs" },
        subject_filter: Option<String> = None => { kind: "string", categories: &["CAMS & Browser Automation"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_IMAP_SUBJECT"), label: "Subject Filter (Optional)", description: "Optional IMAP SUBJECT substring filter." },
        default_attachment_name: String = "cams_cas.pdf".to_string() => { kind: "string", categories: &["CAMS & Browser Automation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAMS_DEFAULT_ATTACHMENT"), label: "Fallback Attachment Filename", description: "Filename assigned when a PDF MIME part omits a filename." },
        imap_username: String = String::new() => { kind: "hidden", categories: &["Internal"], group: "hidden", tier: "hidden", hot_reload: true, env: None, label: "IMAP Username", description: "Runtime per-user override." },
        imap_app_password: String = String::new() => { kind: "hidden", categories: &["Internal"], group: "hidden", tier: "hidden", hot_reload: true, env: None, label: "IMAP Password", description: "Runtime per-user override." },
        cas_pdf_password: Option<String> = None => { kind: "hidden", categories: &["Internal"], group: "hidden", tier: "hidden", hot_reload: true, env: None, label: "CAS PDF Password", description: "Runtime per-user override." },
        vault_user: Option<String> = None => { kind: "hidden", categories: &["Internal"], group: "hidden", tier: "hidden", hot_reload: true, env: None, label: "Vault User", description: "Runtime per-user override." },
        vault_password: Option<String> = None => { kind: "hidden", categories: &["Internal"], group: "hidden", tier: "hidden", hot_reload: true, env: None, label: "Vault Password", description: "Runtime per-user override." },
    }
}

impl CamsAutoConfig {
    pub fn for_user_record(&self, rec: &super::repository::store::UserCamsRecord) -> Self {
        let mut out = self.clone();
        out.enabled = rec.enabled;
        out.imap_host = rec.imap_host.clone();
        out.imap_port = rec.imap_port;
        out.imap_username = rec.imap_username.clone();
        out.imap_app_password = rec.imap_app_password.clone();
        out.imap_mailbox = rec.imap_mailbox.clone();
        out.unseen_only = rec.unseen_only;
        out.max_emails_to_fetch = rec.max_emails_to_fetch.max(1);
        out.subject_filter = rec.subject_filter.clone();
        out.cas_pdf_password = Some(rec.cas_pdf_password.clone()).filter(|s| !s.is_empty());
        out.vault_user = Some(rec.user_id.clone());
        out.vault_password = Some(rec.vault_password.clone()).filter(|s| !s.is_empty());
        out
    }

    pub fn from_env() -> Result<Self, String> {
        let mut cfg: Self = crate::config_loader::load_module_config("cams_automation");
        if cfg.subject_filter.as_deref().map(str::trim).unwrap_or("").is_empty() {
            cfg.subject_filter = None;
        }
        if let Ok(v) = env::var("CAMS_AUTO_ENABLED") { cfg.enabled = v.eq_ignore_ascii_case("true"); }
        if let Ok(v) = env::var("CAMS_IMAP_DRY_RUN") { cfg.dry_run_no_mark_seen = v.eq_ignore_ascii_case("true"); }
        if let Some(v) = env::var("CAMS_IMAP_HOST").ok().filter(|s| !s.trim().is_empty()) { cfg.imap_host = v; }
        if let Some(p) = env::var("CAMS_IMAP_PORT").ok().and_then(|s| s.parse().ok()) { cfg.imap_port = p; }
        if let Some(v) = env::var("CAMS_IMAP_USER").ok().filter(|s| !s.trim().is_empty()) { cfg.imap_username = v; }
        if let Some(v) = env::var("CAMS_IMAP_APP_PASSWORD").ok().filter(|s| !s.trim().is_empty()) { cfg.imap_app_password = v; }
        if let Some(v) = env::var("CAMS_IMAP_MAILBOX").ok().filter(|s| !s.trim().is_empty()) { cfg.imap_mailbox = v; }
        if let Some(v) = env::var("CAMS_IMAP_SENDER").ok().filter(|s| !s.trim().is_empty()) { cfg.sender_filter = v; }
        if let Ok(v) = env::var("CAMS_IMAP_UNSEEN_ONLY") { cfg.unseen_only = v.eq_ignore_ascii_case("true"); }
        if let Some(v) = env::var("CAMS_MAX_EMAILS").ok().and_then(|s| s.parse().ok()) { cfg.max_emails_to_fetch = v; }
        if let Some(v) = env::var("CAMS_DEFAULT_ATTACHMENT").ok().filter(|s| !s.trim().is_empty()) { cfg.default_attachment_name = v; }
        if let Some(v) = env::var("CAMS_IMAP_SUBJECT").ok().filter(|s| !s.trim().is_empty()) { cfg.subject_filter = Some(v); }
        if let Some(s) = env::var("CAMS_IMAP_TIMEOUT_SECS").ok().and_then(|v| v.parse().ok()) { cfg.imap_timeout_secs = s; }
        if let Some(s) = env::var("CAMS_POLL_INTERVAL_SECS").ok().and_then(|v| v.parse().ok()) { cfg.poll_interval_secs = s; }
        if let Some(v) = env::var("CAMS_CAS_PASSWORD").ok().filter(|s| !s.trim().is_empty()) { cfg.cas_pdf_password = Some(v); }
        if let Some(v) = env::var("CAMS_VAULT_USER").ok().filter(|s| !s.trim().is_empty()) { cfg.vault_user = Some(v); }
        if let Some(v) = env::var("CAMS_VAULT_PASSWORD").ok().filter(|s| !s.trim().is_empty()) { cfg.vault_password = Some(v); }
        Ok(cfg)
    }
}