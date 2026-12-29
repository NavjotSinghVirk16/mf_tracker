use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct AdminOpsConfig {
    pub max_sql_rows: usize,
    pub default_log_filter: String,
}

impl Default for AdminOpsConfig {
    fn default() -> Self {
        Self {
            max_sql_rows: 500,
            default_log_filter: "mf_tracker=trace,tower_http=debug".to_string(),
        }
    }
}

impl AdminOpsConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("admin_ops");
        if let Some(v) = env::var("ADMIN_MAX_SQL_ROWS").ok().and_then(|s| s.parse().ok()) { cfg.max_sql_rows = v; }
        if let Some(v) = env::var("RUST_LOG").ok().filter(|s| !s.trim().is_empty()) { cfg.default_log_filter = v; }
        cfg
    }
}
