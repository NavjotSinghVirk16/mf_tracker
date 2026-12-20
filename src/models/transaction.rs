use serde::{Deserialize, Serialize};

// Represents a single mutual fund transaction parsed from a CAMS statement
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Transaction {
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub tx_date: String,     // e.g., "2024-05-15"
    pub tx_type: String,     // e.g., "Purchase", "SIP", "Redemption"
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,   // Gross amount before statutory deductions
    pub stamp_duty: f64,     // Stamp duty deducted on purchase / switch-in
    pub stt: f64,            // STT deducted on equity redemption / switch-out
    pub net_amount: f64,     // Net deployed into units (purchase) or net payout (redemption)
    pub balance_units: Option<f64>,
}
