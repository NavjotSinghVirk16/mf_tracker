use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AuthModuleConfig {
    pub session_ttl_hours: u64,
    pub min_password_length: usize,
    pub max_share_search_results: usize,
}

impl Default for AuthModuleConfig {
    fn default() -> Self {
        Self {
            session_ttl_hours: 12,
            min_password_length: 8,
            max_share_search_results: 10,
        }
    }
}

impl AuthModuleConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("auth");
        if let Ok(v) = env::var("AUTH_SESSION_TTL_HOURS").and_then(|s| s.parse().map_err(|_| env::VarError::NotPresent)) {
            cfg.session_ttl_hours = v;
        }
        if let Ok(v) = env::var("AUTH_MIN_PASSWORD_LEN").and_then(|s| s.parse().map_err(|_| env::VarError::NotPresent)) {
            cfg.min_password_length = v;
        }
        if let Ok(v) = env::var("AUTH_MAX_SHARE_SEARCH").and_then(|s| s.parse().map_err(|_| env::VarError::NotPresent)) {
            cfg.max_share_search_results = v;
        }
        cfg
    }
}
