use std::env;

#[derive(Debug, Clone)]
pub struct CamsAutoConfig {
    pub enabled: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_username: String,
    pub imap_app_password: String,
    pub imap_mailbox: String,
    /// Optional subject filter (e.g., "Consolidated Account Statement")
    pub subject_filter: Option<String>,
    /// If true, fetches PDFs without marking emails `\Seen` (safe for initial testing)
    pub dry_run_no_mark_seen: bool,
    pub poll_interval_secs: u64,
    /// Local CAS upload endpoint, e.g. "http://127.0.0"
    pub target_upload_url: String,
    pub file_field_name: String,
    pub password_field_name: Option<String>,
    pub cas_pdf_password: Option<String>,
    pub auth_bearer_token: Option<String>,
    pub vault_user: Option<String>,
    pub vault_password: Option<String>,
}

impl CamsAutoConfig {
    pub fn from_env() -> Result<Self, String> {
        let enabled = env::var("CAMS_AUTO_ENABLED")
            .unwrap_or_else(|_| "false".to_string())
            .eq_ignore_ascii_case("true");

        let dry_run_no_mark_seen = env::var("CAMS_IMAP_DRY_RUN")
            .unwrap_or_else(|_| "false".to_string())
            .eq_ignore_ascii_case("true");

        let port = env::var("PORT").unwrap_or_else(|_| "8077".to_string());
        let default_upload_url = format!("http://127.0.0.1:{}/api/cas/upload", port.trim());

        Ok(Self {
            enabled,
            imap_host: env::var("CAMS_IMAP_HOST")
                .unwrap_or_else(|_| concat!("imap", ".", "gmail.com").to_string()),
            imap_port: env::var("CAMS_IMAP_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(993),
            imap_username: env::var("CAMS_IMAP_USER").unwrap_or_default(),
            imap_app_password: env::var("CAMS_IMAP_APP_PASSWORD").unwrap_or_default(),
            imap_mailbox: env::var("CAMS_IMAP_MAILBOX").unwrap_or_else(|_| "INBOX".to_string()),
            subject_filter: env::var("CAMS_IMAP_SUBJECT")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            dry_run_no_mark_seen,
            poll_interval_secs: env::var("CAMS_POLL_INTERVAL_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(900),
            target_upload_url: env::var("CAMS_TARGET_UPLOAD_URL")
                .unwrap_or(default_upload_url),
            file_field_name: env::var("CAMS_UPLOAD_FILE_FIELD")
                .unwrap_or_else(|_| "file".to_string()),
            password_field_name: Some(
                env::var("CAMS_UPLOAD_PASSWORD_FIELD").unwrap_or_else(|_| "password".to_string()),
            ),
            cas_pdf_password: env::var("CAMS_CAS_PASSWORD")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            auth_bearer_token: env::var("CAMS_INTERNAL_AUTH_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            vault_user: env::var("CAMS_VAULT_USER")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            vault_password: env::var("CAMS_VAULT_PASSWORD")
                .ok()
                .filter(|s| !s.trim().is_empty()),
        })
    }

    pub fn for_user_record(&self, rec: &super::repository::store::UserCamsRecord) -> Self {
        let mut out = self.clone();
        out.enabled = rec.enabled;
        out.imap_host = rec.imap_host.clone();
        out.imap_port = rec.imap_port;
        out.imap_username = rec.imap_username.clone();
        out.imap_app_password = rec.imap_app_password.clone();
        out.imap_mailbox = rec.imap_mailbox.clone();
        out.subject_filter = rec.subject_filter.clone();
        out.cas_pdf_password = Some(rec.cas_pdf_password.clone()).filter(|s| !s.is_empty());
        out.vault_user = Some(rec.user_id.clone());
        out.vault_password = Some(rec.vault_password.clone()).filter(|s| !s.is_empty());
        out.auth_bearer_token = None;
        out
    }
}
