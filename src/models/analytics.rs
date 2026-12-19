// `Serialize` comes from the `serde` crate. It converts Rust structs -> JSON text.
use serde::Serialize;

// An `enum` restricts a field to ONLY these exact choices (no typos like "eqity").
#[derive(Serialize, Clone, Debug)]
pub enum Category {
    Equity,
    Debt,
    Hybrid,
    Other,
}

// This struct represents ONE row in your main dashboard table (Image 1).
#[derive(Serialize, Debug)]
pub struct FundSummary {
    pub isin: String,                     // e.g., "INF179K01XQ0"
    pub fund_name: String,                // e.g., "HDFC Mid-Cap Opp Dir-G"
    pub category: Category,               // e.g., Category::Equity
    pub folio: String,                    // e.g., "11517224 / 19"
    pub amount_invested: f64,             // Total money put in (f64 = decimal number)
    pub current_value: f64,               // Active units * Latest NAV
    pub absolute_gain: f64,               // current_value - amount_invested
    pub absolute_gain_pct: f64,           // (absolute_gain / amount_invested) * 100
    pub xirr: f64,                        // Annualized return percentage
    pub todays_gain: f64,                 // Active units * (Latest NAV - Yesterday NAV)
    pub todays_change_pct_of_total: f64,  // (todays_gain / Total Portfolio Value) * 100
}

// This is the complete JSON package sent to your frontend website.
#[derive(Serialize, Debug)]
pub struct DashboardResponse {
    pub funds: Vec<FundSummary>,          // `Vec<T>` is Rust's dynamic list (like Java's ArrayList)
    pub overall_invested: f64,
    pub overall_current_value: f64,
    pub overall_gain: f64,
    pub overall_xirr: f64,
    pub overall_todays_gain: f64,
}
