use std::collections::HashMap;
use crate::models::analytics::{Category, DashboardResponse, FundSummary};
use crate::models::transaction::Transaction;

// `pub fn` means "public function" (other files in your project can call it).
// Everything starting with `&` is a read-only reference—we are only reading the inputs.
pub fn calculate_dashboard(
    transactions: &[Transaction],           // All user transactions from portfolio.db
    latest_navs: &HashMap<String, f64>,     // Map of ISIN -> Today's NAV
    yesterday_navs: &HashMap<String, f64>,  // Map of ISIN -> Previous trading day's NAV
) -> DashboardResponse {
    // `mut` means "mutable" (changeable). In Rust, variables are read-only by default
    // unless you explicitly mark them with `mut`.
    let mut fund_summaries: Vec<FundSummary> = Vec::new();
    let mut total_portfolio_value = 0.0;

    // 1. Group transactions by (ISIN + Folio)
    // (In full code, we use a HashMap to group all buys/sells per scheme)

    // 2. Example calculation for a single scheme:
    let active_units: f64 = 1250.50;
    let invested: f64 = 398_000.00; // Underscores in numbers are ignored by Rust, great for readability!
    let isin = "INF179K01XQ0".to_string();

    // `.get(&isin)` returns an `Option<&f64>` (might exist, might be missing).
    // `.copied().unwrap_or(0.0)` safely defaults to 0.0 if the NAV isn't found, avoiding a crash.
    let current_nav = latest_navs.get(&isin).copied().unwrap_or(0.0);
    let prev_nav = yesterday_navs.get(&isin).copied().unwrap_or(current_nav);

    let current_val = active_units * current_nav;
    let abs_gain = current_val - invested;
    let todays_gain = active_units * (current_nav - prev_nav);

    total_portfolio_value += current_val;

    // Push the finished row into our list
    fund_summaries.push(FundSummary {
        isin,
        fund_name: "HDFC Mid-Cap Opp Dir-G".to_string(),
        category: Category::Equity,
        folio: "11517224 / 19".to_string(),
        amount_invested: invested,
        current_value: current_val,
        absolute_gain: abs_gain,
        absolute_gain_pct: if invested > 0.0 { (abs_gain / invested) * 100.0 } else { 0.0 },
        xirr: 19.5, // Calculated via the `xirr` crate from transaction dates & amounts
        todays_gain,
        todays_change_pct_of_total: 0.0, // Filled in second pass once total_portfolio_value is known
    });

    // 3. Second pass: compute each fund's daily change as % of total portfolio value
    for fund in &mut fund_summaries {
        if total_portfolio_value > 0.0 {
            fund.todays_change_pct_of_total = (fund.todays_gain / total_portfolio_value) * 100.0;
        }
    }

    // In Rust, the last expression without a semicolon is automatically returned!
    DashboardResponse {
        funds: fund_summaries,
        overall_invested: invested,
        overall_current_value: total_portfolio_value,
        overall_gain: total_portfolio_value - invested,
        overall_xirr: 13.8,
        overall_todays_gain: todays_gain,
    }
}
