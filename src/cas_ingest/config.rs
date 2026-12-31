use serde::Deserialize;
use std::env;

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct TaxRateSlab {
    pub from: String,
    pub rate: f64,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct CasIngestConfig {
    pub max_upload_mb: usize,
    pub casparser_bin: String,
    pub history_limit: usize,
    pub reconciliation_tolerance: f64,
    pub stamp_duty_tolerance: f64,
    pub stt_tolerance: f64,
    pub stamp_duty_rates: Vec<TaxRateSlab>,
    pub stt_rates: Vec<TaxRateSlab>,
    pub equity_keywords: Vec<String>,
    pub debt_keywords: Vec<String>,
    pub hybrid_keywords: Vec<String>,
    pub date_formats: Vec<String>,
}

impl Default for CasIngestConfig {
    fn default() -> Self {
        let to_vec = |arr: &[&str]| arr.iter().map(|s| (*s).to_string()).collect();
        Self {
            max_upload_mb: 25,
            casparser_bin: "/opt/casparser/bin/casparser".to_string(),
            history_limit: 25,
            reconciliation_tolerance: 0.001,
            stamp_duty_tolerance: 0.05,
            stt_tolerance: 1.0,
            stamp_duty_rates: vec![
                TaxRateSlab { from: "1970-01-01".into(), rate: 0.0 },
                TaxRateSlab { from: "2020-07-01".into(), rate: 0.00005 },
            ],
            stt_rates: vec![
                TaxRateSlab { from: "1970-01-01".into(), rate: 0.0 },
                TaxRateSlab { from: "2004-10-01".into(), rate: 0.0025 },
                TaxRateSlab { from: "2013-06-01".into(), rate: 0.00001 },
            ],
            equity_keywords: to_vec(&["equity", "elss", "index", "etf", "mid cap", "small cap", "large cap", "flexi cap"]),
            debt_keywords: to_vec(&["debt", "liquid", "gilt", "money market", "overnight", "corporate bond"]),
            hybrid_keywords: to_vec(&["hybrid", "balanced", "arbitrage", "multi asset"]),
            date_formats: to_vec(&["%Y-%m-%d", "%d-%b-%Y", "%d/%m/%Y", "%d-%m-%Y"]),
        }
    }
}
impl CasIngestConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("cas_ingest");
        if let Some(v) = env::var("CAS_MAX_UPLOAD_MB").ok().and_then(|s| s.parse().ok()) { cfg.max_upload_mb = v; }
        if let Some(v) = env::var("CASPARSER_BIN").ok().filter(|s| !s.trim().is_empty()) { cfg.casparser_bin = v; }
        if let Some(v) = env::var("CAS_HISTORY_LIMIT").ok().and_then(|s| s.parse().ok()) { cfg.history_limit = v; }
        if let Some(v) = env::var("CAS_RECONCILE_TOLERANCE").ok().and_then(|s| s.parse().ok()) { cfg.reconciliation_tolerance = v; }
        if let Some(v) = env::var("CAS_STAMP_DUTY_TOLERANCE").ok().and_then(|s| s.parse().ok()) { cfg.stamp_duty_tolerance = v; }
        if let Some(v) = env::var("CAS_STT_TOLERANCE").ok().and_then(|s| s.parse().ok()) { cfg.stt_tolerance = v; }
        if let Some(v) = env::var("CAS_STAMP_DUTY_RATES").ok().and_then(|s| serde_json::from_str(&s).ok()) { cfg.stamp_duty_rates = v; }
        if let Some(v) = env::var("CAS_STT_RATES").ok().and_then(|s| serde_json::from_str(&s).ok()) { cfg.stt_rates = v; }
        cfg
    }
}
