use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub enum Category {
    Equity,
    Debt,
    Hybrid,
    Other,
}

#[derive(Serialize, Debug)]
pub struct FundSummary {
    pub isin: String,                     // e.g., "INF179K01XQ0"
    pub fund_name: String,                // e.g., "HDFC Mid-Cap Opp Dir-G"
    pub category: Category,               // e.g., Category::Equity
    pub folio: String,                    // e.g., "11517224 / 19"
    pub is_active: bool,                  // true if active_units > 0.0001, false if fully exited
    pub active_units: f64,                // Remaining units currently held (0.0 for exited funds)
    pub amount_invested: f64,             // Remaining FIFO cost basis of active units (0.0 for exited funds)
    pub current_value: f64,               // active_units * Latest NAV (0.0 for exited funds)
    pub unrealised_gain: f64,             // current_value - amount_invested
    pub unrealised_gain_pct: f64,         // (unrealised_gain / amount_invested) * 100
    pub realised_gain: f64,               // Cumulative profit/loss booked on redemptions/switch-outs
    pub absolute_gain: f64,               // Total gain/loss = unrealised_gain + realised_gain
    pub absolute_gain_pct: f64,           // Return % on active invested capital (or total cost sold for exited funds)
    pub xirr: f64,                        // Annualized return percentage across full cash-flow history
    pub todays_gain: f64,                 // active_units * (Latest NAV - Yesterday NAV)
    pub todays_change_pct_of_total: f64,  // (todays_gain / Total Portfolio Value) * 100
}

#[derive(Serialize, Debug)]
pub struct DashboardResponse {
    pub funds: Vec<FundSummary>,          // Active holdings (sorted by current_value desc)
    pub exited_funds: Vec<FundSummary>,   // Fully exited holdings (sorted by absolute realised_gain desc)
    pub overall_invested: f64,
    pub overall_current_value: f64,
    pub overall_unrealised_gain: f64,
    pub overall_realised_gain: f64,
    pub overall_gain: f64,                // overall_unrealised_gain + overall_realised_gain
    pub overall_xirr: f64,
    pub overall_todays_gain: f64,
}
