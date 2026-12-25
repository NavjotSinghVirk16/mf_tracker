use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AdminOpsConfig {
    pub max_sql_rows: usize,
    pub sse_keepalive_secs: u64,
}

impl Default for AdminOpsConfig {
    fn default() -> Self {
        Self { max_sql_rows: 500, sse_keepalive_secs: 25 }
    }
}

impl AdminOpsConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("admin_ops");
        if let Some(v) = env::var("ADMIN_MAX_SQL_ROWS").ok().and_then(|s| s.parse().ok()) { cfg.max_sql_rows = v; }
        if let Some(v) = env::var("ADMIN_SSE_KEEPALIVE_SECS").ok().and_then(|s| s.parse().ok()) { cfg.sse_keepalive_secs = v; }
        cfg
    }
}
