use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct PortfolioConfig {
    pub default_sec_112a_limit: f64,
    pub reversal_match_window_days: i64,
    pub reversal_unit_tolerance: f64,
    pub reversal_amount_tolerance: f64,
    pub active_units_epsilon: f64,
    pub default_tx_days: i64,
    pub equity_ltcg_months: u32,
    pub debt_cutoff_date: String,
    pub ltcg_reform_date: String,
    pub legacy_ltcg_months: u32,
    pub post_reform_ltcg_months: u32,
    pub xirr_max_iters: usize,
    pub xirr_initial_guesses: Vec<f64>,
    pub xlsx_sheet_name: String,
    pub reversal_keywords: Vec<String>,
}

impl Default for PortfolioConfig {
    fn default() -> Self {
        Self {
            default_sec_112a_limit: 125_000.0,
            reversal_match_window_days: 15,
            reversal_unit_tolerance: 0.0001,
            reversal_amount_tolerance: 1.0,
            active_units_epsilon: 0.0001,
            default_tx_days: 30,
            equity_ltcg_months: 12,
            debt_cutoff_date: "2023-04-01".to_string(),
            ltcg_reform_date: "2024-07-23".to_string(),
            legacy_ltcg_months: 36,
            post_reform_ltcg_months: 24,
            xirr_max_iters: 35,
            xirr_initial_guesses: vec![0.12, 0.0, -0.15, 0.30],
            xlsx_sheet_name: "Portfolio Ledger".to_string(),
            reversal_keywords: crate::utils::default_reversal_keywords(),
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
        if let Some(v) = env::var("PORTFOLIO_EQUITY_LTCG_MONTHS").ok().and_then(|s| s.parse().ok()) { cfg.equity_ltcg_months = v; }
        if let Some(v) = env::var("PORTFOLIO_XIRR_MAX_ITERS").ok().and_then(|s| s.parse().ok()) { cfg.xirr_max_iters = v; }
        if let Some(v) = env::var("PORTFOLIO_XLSX_SHEET").ok().filter(|s| !s.trim().is_empty()) { cfg.xlsx_sheet_name = v; }
        if let Some(raw) = env::var("PORTFOLIO_REVERSAL_KEYWORDS").ok().filter(|s| !s.trim().is_empty()) {
            cfg.reversal_keywords = raw.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
        }
        cfg
    }
}
