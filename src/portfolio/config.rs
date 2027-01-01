use std::env;

crate::define_module_config! {
    module: "portfolio",
    title: "Portfolio, FIFO & Capital Gains",
    description: "Indian tax rules (Sec 111A/112A/50AA), XIRR solver, and Excel export.",
    struct PortfolioConfig {
        default_sec_112a_limit: f64 = 125_000.0 => { kind: "float", categories: &["Taxation", "Portfolio & FIFO"], group: "primary", tier: "regular", hot_reload: true, env: Some("PORTFOLIO_SEC_112A_LIMIT"), label: "Annual Sec 112A LTCG Limit", description: "Annual tax-free Indian Equity LTCG exemption threshold used by the Section 112A tax-harvesting scanner.", min: 0.0, unit: "₹" },
        equity_ltcg_months: u32 = 12 => { kind: "int", categories: &["Taxation"], group: "primary", tier: "regular", hot_reload: true, env: Some("PORTFOLIO_EQUITY_LTCG_MONTHS"), label: "Equity LTCG Holding", description: "Minimum holding period in months for Equity funds to qualify as LTCG (Sec 112A).", min: 1.0, max: 120.0, unit: "months" },
        debt_cutoff_date: String = "2023-04-01".to_string() => { kind: "string", categories: &["Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Sec 50AA Debt Cutoff Date", description: "Acquisition cutoff date (YYYY-MM-DD) after which Debt funds are always taxed as STCG.", example: "2023-04-01" },
        ltcg_reform_date: String = "2024-07-23".to_string() => { kind: "string", categories: &["Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Budget 2024 LTCG Reform Date", description: "Effective sale date (YYYY-MM-DD) switching Hybrid/legacy Debt LTCG holding to 24 months.", example: "2024-07-23" },
        post_reform_ltcg_months: u32 = 24 => { kind: "int", categories: &["Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Post-Reform LTCG Holding", description: "Holding period required for Hybrid/legacy Debt sales on or after reform date.", min: 1.0, max: 120.0, unit: "months" },
        legacy_ltcg_months: u32 = 36 => { kind: "int", categories: &["Taxation"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Legacy LTCG Holding", description: "Holding period required for Hybrid/legacy Debt sales prior to reform date.", min: 1.0, max: 120.0, unit: "months" },
        default_tx_days: i64 = 30 => { kind: "int", categories: &["Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_DEFAULT_TX_DAYS"), label: "Default Ledger Lookback", description: "Fallback API lookback window when date query parameters are omitted.", min: 0.0, max: 36500.0, unit: "days" },
        xlsx_sheet_name: String = "Portfolio Ledger".to_string() => { kind: "string", categories: &["Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_XLSX_SHEET"), label: "Excel Export Sheet Name", description: "Worksheet tab name inside exported .xlsx portfolio ledger workbooks." },
        reversal_match_window_days: i64 = 15 => { kind: "int", categories: &["Portfolio & FIFO", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_REVERSAL_DAYS"), label: "Bounced SIP Match Window", description: "Maximum day window for pairing negative bounce/reversal entries with original purchases.", min: 1.0, max: 90.0, unit: "days" },
        reversal_unit_tolerance: f64 = 0.0001 => { kind: "float", categories: &["Portfolio & FIFO", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_REVERSAL_UNIT_TOL"), label: "Reversal Unit Match Tolerance", description: "Maximum allowed unit delta when matching a reversal against an original purchase.", min: 0.0, unit: "units" },
        reversal_amount_tolerance: f64 = 1.0 => { kind: "float", categories: &["Portfolio & FIFO", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_REVERSAL_AMT_TOL"), label: "Reversal Amount Match Tolerance", description: "Maximum allowed rupee delta when matching a reversal against an original purchase.", min: 0.0, unit: "₹" },
        active_units_epsilon: f64 = 0.0001 => { kind: "float", categories: &["Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_ACTIVE_EPSILON"), label: "Active Holding Epsilon", description: "Minimum remaining units required to classify a holding as Active rather than Exited.", min: 0.0, unit: "units" },
        xirr_max_iters: usize = 35 => { kind: "int", categories: &["Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_XIRR_MAX_ITERS"), label: "XIRR Solver Max Iterations", description: "Maximum Newton-Raphson iterations per point when solving rolling XIRR.", min: 10.0, max: 500.0 },
        xirr_initial_guesses: Vec<f64> = vec![0.12, 0.0, -0.15, 0.30] => { kind: "float_array", categories: &["Portfolio & FIFO"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "XIRR Solver Initial Guesses", description: "Fallback seed rates tried by the Newton-Raphson XIRR solver if warm start diverges." },
        reversal_keywords: Vec<String> = crate::utils::default_reversal_keywords() => { kind: "string_array", categories: &["Portfolio & FIFO", "CAS Import & Parsing"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("PORTFOLIO_REVERSAL_KEYWORDS"), label: "Reversal / Bounce Keywords", description: "Lowercase phrases in transaction remarks identifying bounced or reversed entries." },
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
