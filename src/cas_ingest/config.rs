use serde::{Deserialize, Serialize};
use std::env;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaxRateSlab {
    pub from: String,
    pub rate: f64,
}

crate::define_module_config! {
    module: "cas_ingest",
    title: "CAS PDF Ingestion & Reconciliation",
    description: "Upload size limits, casparser binary path, statutory tax slabs, and category keywords.",
    struct CasIngestConfig {
        max_upload_mb: usize = 25 => { kind: "int", categories: &["CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: false, env: Some("CAS_MAX_UPLOAD_MB"), label: "Max CAS PDF Upload Size", description: "Maximum multipart upload size accepted by /api/cas/upload.", min: 1.0, max: 250.0, unit: "MB" },
        casparser_bin: String = "/opt/casparser/bin/casparser".to_string() => { kind: "string", categories: &["CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CASPARSER_BIN"), label: "casparser CLI Binary Path", description: "Path to the Python casparser executable used to decrypt and parse CAS PDFs." },
        history_limit: usize = 25 => { kind: "int", categories: &["CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_HISTORY_LIMIT"), label: "Import History Rows Shown", description: "Number of recent CAS import batches shown in CAS Import history.", min: 1.0, max: 500.0, unit: "rows" },
        reconciliation_tolerance: f64 = 0.001 => { kind: "float", categories: &["CAS Import & Parsing", "Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_RECONCILE_TOLERANCE"), label: "Unit Reconciliation Tolerance", description: "Unit variance threshold before flagging a CAS closing-balance mismatch warning.", min: 0.0, unit: "units" },
        stamp_duty_tolerance: f64 = 0.05 => { kind: "float", categories: &["Taxation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_STAMP_DUTY_TOLERANCE"), label: "Stamp Duty Match Tolerance", description: "Allowed rupee rounding variance when pairing STAMP_DUTY_TAX rows to purchases.", min: 0.0, unit: "₹" },
        stt_tolerance: f64 = 1.0 => { kind: "float", categories: &["Taxation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_STT_TOLERANCE"), label: "STT Match Tolerance", description: "Allowed rupee rounding variance when pairing STT_TAX rows to redemptions.", min: 0.0, unit: "₹" },
        stamp_duty_rates: Vec<TaxRateSlab> = vec![TaxRateSlab { from: "1970-01-01".into(), rate: 0.0 }, TaxRateSlab { from: "2020-07-01".into(), rate: 0.00005 }] => { kind: "json_array", categories: &["Taxation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_STAMP_DUTY_RATES"), label: "Stamp Duty Rate Slabs (JSON)", description: "Effective-date statutory stamp duty rate slabs used to score purchase tax pairing." },
        stt_rates: Vec<TaxRateSlab> = vec![TaxRateSlab { from: "1970-01-01".into(), rate: 0.0 }, TaxRateSlab { from: "2004-10-01".into(), rate: 0.0025 }, TaxRateSlab { from: "2013-06-01".into(), rate: 0.00001 }] => { kind: "json_array", categories: &["Taxation", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("CAS_STT_RATES"), label: "STT Rate Slabs (JSON)", description: "Effective-date statutory STT rate slabs used to score equity/hybrid redemption tax pairing." },
        equity_keywords: Vec<String> = ["equity", "elss", "index", "etf", "mid cap", "small cap", "large cap", "flexi cap"].iter().map(|s| (*s).to_string()).collect() => { kind: "string_array", categories: &["CAS Import & Parsing", "Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Equity Category Keywords", description: "Keywords classifying unmapped schemes into Equity." },
        debt_keywords: Vec<String> = ["debt", "liquid", "gilt", "money market", "overnight", "corporate bond"].iter().map(|s| (*s).to_string()).collect() => { kind: "string_array", categories: &["CAS Import & Parsing", "Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Debt Category Keywords", description: "Keywords classifying unmapped schemes into Debt." },
        hybrid_keywords: Vec<String> = ["hybrid", "balanced", "arbitrage", "multi asset"].iter().map(|s| (*s).to_string()).collect() => { kind: "string_array", categories: &["CAS Import & Parsing", "Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Hybrid Category Keywords", description: "Keywords classifying unmapped schemes into Hybrid." },
        date_formats: Vec<String> = ["%Y-%m-%d", "%d-%b-%Y", "%d/%m/%Y", "%d-%m-%Y"].iter().map(|s| (*s).to_string()).collect() => { kind: "string_array", categories: &["CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Accepted CAS Date Formats", description: "Chrono strftime patterns accepted when parsing CAS statement dates." },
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
