use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CasIngestConfig {
    pub max_upload_mb: usize,
    pub casparser_bin: String,
    pub history_limit: usize,
}

impl Default for CasIngestConfig {
    fn default() -> Self {
        Self {
            max_upload_mb: 25,
            casparser_bin: "/opt/casparser/bin/casparser".to_string(),
            history_limit: 25,
        }
    }
}

impl CasIngestConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("cas_ingest");
        if let Some(v) = env::var("CAS_MAX_UPLOAD_MB").ok().and_then(|s| s.parse().ok()) { cfg.max_upload_mb = v; }
        if let Some(v) = env::var("CASPARSER_BIN").ok().filter(|s| !s.trim().is_empty()) { cfg.casparser_bin = v; }
        if let Some(v) = env::var("CAS_HISTORY_LIMIT").ok().and_then(|s| s.parse().ok()) { cfg.history_limit = v; }
        cfg
    }
}
