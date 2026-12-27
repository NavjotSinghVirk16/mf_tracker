use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CamsAutoConfig {
    pub enabled: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_username: String,
    pub imap_app_password: String,
    pub imap_mailbox: String,
    pub sender_filter: String,
    pub unseen_only: bool,
    pub max_emails_to_fetch: usize,
    pub default_attachment_name: String,
    pub subject_filter: Option<String>,
    pub dry_run_no_mark_seen: bool,
    pub imap_timeout_secs: u64,
    pub poll_interval_secs: u64,
    pub target_upload_url: String,
    pub file_field_name: String,
    pub password_field_name: Option<String>,
    pub cas_pdf_password: Option<String>,
    pub auth_bearer_token: Option<String>,
    pub vault_user: Option<String>,
    pub vault_password: Option<String>,
}

impl Default for CamsAutoConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            imap_host: concat!("imap", ".", "gmail.com").to_string(),
            imap_port: 993,
            imap_username: String::new(),
            imap_app_password: String::new(),
            imap_mailbox: "INBOX".to_string(),
            sender_filter: concat!("donotreply@", "camsonline.com").to_string(),
            unseen_only: true,
            max_emails_to_fetch: 1,
            default_attachment_name: "cams_cas.pdf".to_string(),
            subject_filter: None,
            dry_run_no_mark_seen: false,
            imap_timeout_secs: 25,
            poll_interval_secs: 900,
            target_upload_url: crate::config::AppConfig::loopback_url("/api/cas/upload"),
            file_field_name: "file".to_string(),
            password_field_name: Some("password".to_string()),
            cas_pdf_password: None,
            auth_bearer_token: None,
            vault_user: None,
            vault_password: None,
        }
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
        out.auth_bearer_token = None;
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
        if let Some(v) = env::var("CAMS_TARGET_UPLOAD_URL").ok().filter(|s| !s.trim().is_empty()) { cfg.target_upload_url = v; }
        if let Some(v) = env::var("CAMS_UPLOAD_FILE_FIELD").ok().filter(|s| !s.trim().is_empty()) { cfg.file_field_name = v; }
        if let Some(v) = env::var("CAMS_UPLOAD_PASSWORD_FIELD").ok().filter(|s| !s.trim().is_empty()) { cfg.password_field_name = Some(v); }
        if let Some(v) = env::var("CAMS_CAS_PASSWORD").ok().filter(|s| !s.trim().is_empty()) { cfg.cas_pdf_password = Some(v); }
        if let Some(v) = env::var("CAMS_INTERNAL_AUTH_TOKEN").ok().filter(|s| !s.trim().is_empty()) { cfg.auth_bearer_token = Some(v); }
        if let Some(v) = env::var("CAMS_VAULT_USER").ok().filter(|s| !s.trim().is_empty()) { cfg.vault_user = Some(v); }
        if let Some(v) = env::var("CAMS_VAULT_PASSWORD").ok().filter(|s| !s.trim().is_empty()) { cfg.vault_password = Some(v); }
        Ok(cfg)
    }
}