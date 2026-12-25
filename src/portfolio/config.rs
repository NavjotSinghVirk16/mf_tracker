use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PortfolioConfig {
    pub default_sec_112a_limit: f64,
    pub reversal_match_window_days: i64,
    pub active_units_epsilon: f64,
    pub default_tx_days: i64,
}

impl Default for PortfolioConfig {
    fn default() -> Self {
        Self {
            default_sec_112a_limit: 125_000.0,
            reversal_match_window_days: 15,
            active_units_epsilon: 0.0001,
            default_tx_days: 30,
        }
    }
}

impl PortfolioConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("portfolio");
        if let Some(v) = env::var("PORTFOLIO_SEC_112A_LIMIT").ok().and_then(|s| s.parse().ok()) { cfg.default_sec_112a_limit = v; }
        if let Some(v) = env::var("PORTFOLIO_REVERSAL_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.reversal_match_window_days = v; }
        if let Some(v) = env::var("PORTFOLIO_ACTIVE_EPSILON").ok().and_then(|s| s.parse().ok()) { cfg.active_units_epsilon = v; }
        if let Some(v) = env::var("PORTFOLIO_DEFAULT_TX_DAYS").ok().and_then(|s| s.parse().ok()) { cfg.default_tx_days = v; }
        cfg
    }
}
