use serde::{Deserialize, Serialize};

// Represents a single mutual fund transaction parsed from a CAMS statement
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Transaction {
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub tx_date: String,     // e.g., "2024-05-15"
    pub tx_type: String,     // e.g., "Purchase", "SIP", "Redemption"
    pub units: f64,
    pub nav: f64,
    pub amount: f64,
    pub balance_units: Option<f64>,
}
