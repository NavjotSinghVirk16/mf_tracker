use crate::portfolio::config::PortfolioConfig;
use crate::utils::round2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnHorizonMode {
    SimpleUnder1Y,
    SimpleUnder30D,
    AlwaysXirr,
}

impl ReturnHorizonMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "simple_under_30d" => Self::SimpleUnder30D,
            "always_xirr" => Self::AlwaysXirr,
            _ => Self::SimpleUnder1Y,
        }
    }

    pub fn threshold_days(self) -> i64 {
        match self {
            Self::SimpleUnder1Y => 365,
            Self::SimpleUnder30D => 30,
            Self::AlwaysXirr => 0,
        }
    }
}

/// Computes time-weighted Modified Dietz simple return (%) for short horizons.
/// Outflows are negative (`-gross`), inflows are positive (`+net`).
pub fn compute_modified_dietz_pct(cashflows: &[(f64, f64)], terminal_day: f64, terminal_value: f64) -> f64 {
    if terminal_day <= 0.0 || cashflows.is_empty() {
        return 0.0;
    }
    let mut net_external_flow = 0.0;
    let mut weighted_capital = 0.0;
    for &(day_offset, cf) in cashflows {
        let external = -cf;
        net_external_flow += external;
        let weight = ((terminal_day - day_offset).max(0.0) / terminal_day).clamp(0.0, 1.0);
        weighted_capital += external * weight;
    }
    let gain = terminal_value - net_external_flow;
    let denom = if weighted_capital > 1.0 { weighted_capital } else { net_external_flow.abs() };
    if denom <= 1.0 { 0.0 } else { (gain / denom) * 100.0 }
}

/// Solves annualized XIRR via warm-started Newton-Raphson iterations.
pub fn solve_warm_xirr_with_cfg(
    cfg: &PortfolioConfig,
    cashflows: &[(f64, f64)],
    terminal_day: f64,
    terminal_value: f64,
    initial_guess: f64,
) -> Option<f64> {
    let max_iters = cfg.xirr_max_iters.max(10);
    let mut guesses = vec![initial_guess];
    guesses.extend_from_slice(&cfg.xirr_initial_guesses);
    for g in guesses {
        let mut rate = g.clamp(-0.95, 10.0);
        for _ in 0..max_iters {
            let base = 1.0 + rate;
            if base <= 1e-6 { break; }
            let mut npv = terminal_value * base.powf(-terminal_day / 365.0);
            let mut d_npv = (-terminal_day / 365.0) * terminal_value * base.powf((-terminal_day / 365.0) - 1.0);
            for &(t, cf) in cashflows {
                let exp = -t / 365.0;
                let disc = base.powf(exp);
                npv += cf * disc;
                d_npv += exp * cf * base.powf(exp - 1.0);
            }
            if npv.abs() < 1e-4 { return if rate.is_finite() { Some(rate) } else { None }; }
            if d_npv.abs() < 1e-12 { break; }
            let next = rate - (npv / d_npv);
            if !next.is_finite() || next <= -0.999 || next > 50.0 { break; }
            if (next - rate).abs() < 1e-7 { return Some(next); }
            rate = next;
        }
    }
    None
}

pub fn solve_warm_xirr(cashflows: &[(f64, f64)], terminal_day: f64, terminal_value: f64, initial_guess: f64) -> Option<f64> {
    solve_warm_xirr_with_cfg(&PortfolioConfig::load(), cashflows, terminal_day, terminal_value, initial_guess)
}

/// Evaluates either Modified Dietz simple return (< threshold) or annualized XIRR (>= threshold).
/// Returns `(return_pct, is_annualized, updated_warm_rate)`.
pub fn compute_horizon_return(
    cfg: &PortfolioConfig,
    mode: ReturnHorizonMode,
    cashflows: &[(f64, f64)],
    holding_days: i64,
    terminal_value: f64,
    warm_guess: f64,
) -> (f64, bool, f64) {
    if cashflows.is_empty() || holding_days < 1 {
        return (0.0, mode == ReturnHorizonMode::AlwaysXirr, warm_guess);
    }
    let span = holding_days.max(1) as f64;
    let thresh = mode.threshold_days();
    if thresh > 0 && holding_days < thresh {
        let simple = compute_modified_dietz_pct(cashflows, span, terminal_value);
        return (round2(simple), false, warm_guess);
    }
    let cap = cfg.xirr_display_cap_pct.max(50.0);
    if let Some(r) = solve_warm_xirr_with_cfg(cfg, cashflows, span, terminal_value, warm_guess) {
        let pct = (r * 100.0).clamp(-cap, cap);
        (round2(pct), true, r)
    } else {
        let fallback = compute_modified_dietz_pct(cashflows, span, terminal_value).clamp(-cap, cap);
        (round2(fallback), true, warm_guess)
    }
}
