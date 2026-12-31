use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct AuthModuleConfig {
    pub allow_registration: bool,
    pub session_ttl_hours: u64,
    pub min_password_length: usize,
    pub max_user_id_length: usize,
    pub max_display_name_length: usize,
    pub max_email_length: usize,
    pub allowed_user_id_symbols: String,
    pub session_cookie_name: String,
    pub max_share_search_results: usize,
    pub default_hitl_reversal_level: String,
}

impl Default for AuthModuleConfig {
    fn default() -> Self {
        Self {
            allow_registration: true,
            session_ttl_hours: 12,
            min_password_length: 8,
            max_user_id_length: 64,
            max_display_name_length: 100,
            max_email_length: 120,
            allowed_user_id_symbols: "@._-".to_string(),
            session_cookie_name: "mf_session".to_string(),
            max_share_search_results: 10,
            default_hitl_reversal_level: "always".to_string(),
        }
    }
}

impl AuthModuleConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("auth");
        if let Ok(v) = env::var("AUTH_ALLOW_REGISTRATION") {
            let t = v.trim();
            if !t.is_empty() { cfg.allow_registration = t.eq_ignore_ascii_case("true"); }
        }
        if let Some(v) = env::var("AUTH_SESSION_TTL_HOURS").ok().and_then(|s| s.parse().ok()) { cfg.session_ttl_hours = v; }
        if let Some(v) = env::var("AUTH_MIN_PASSWORD_LEN").ok().and_then(|s| s.parse().ok()) { cfg.min_password_length = v; }
        if let Some(v) = env::var("AUTH_MAX_SHARE_SEARCH").ok().and_then(|s| s.parse().ok()) { cfg.max_share_search_results = v; }
        if let Some(v) = env::var("AUTH_COOKIE_NAME").ok().filter(|s| !s.trim().is_empty()) { cfg.session_cookie_name = v; }
        cfg
    }
}
