use crate::portfolio::{config::PortfolioConfig, models::analytics::Category};
use chrono::NaiveDate;
use rusqlite::Connection;
use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct PortfolioTxRow {
    pub folio_no: String, pub amc_name: String, pub isin: String, pub scheme_code: Option<i64>,
    pub fund_name: String, pub category: String, pub tx_date: String,
    pub tx_type: String, pub description: String, pub units: f64,
    pub nav: f64, pub gross_amount: f64, pub stamp_duty: f64, pub stt: f64, pub net_amount: f64,
    pub balance_units: Option<f64>, pub tx_fingerprint: String, pub reversed_tx_fingerprint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FifoLot {
    pub purchase_date: NaiveDate,
    pub purchase_nav: f64,
    pub units: f64,
    pub cost: f64,
    pub is_synthetic: bool,
    pub tx_fingerprint: String,
}

pub fn has_ambiguous_transactions(conn: &Connection) -> bool {
    conn.query_row("SELECT COUNT(*) > 0 FROM transactions WHERE review_status IN ('pending_review', 'hold')", [], |r| r.get(0)).unwrap_or(false)
}

pub fn load_all_portfolio_transactions(conn: &Connection) -> Result<Vec<PortfolioTxRow>, String> {
    let mut stmt = conn.prepare(
        "SELECT f.folio_no, f.amc_name, t.isin, t.scheme_code, t.fund_name, t.category, t.tx_date, t.tx_type, t.description, t.units, t.nav, t.gross_amount, t.stamp_duty, t.stt, t.net_amount, t.balance_units, t.tx_fingerprint, t.reversed_tx_fingerprint
         FROM transactions t JOIN folios f ON f.id = t.folio_id
         WHERE t.review_status = 'confirmed'
         ORDER BY t.tx_date ASC, CASE WHEN t.units > 0 THEN 0 WHEN t.units = 0 THEN 1 ELSE 2 END ASC, t.id ASC"
    ).map_err(|e| format!("Failed preparing portfolio query: {e}"))?;
    let rows = stmt.query_map([], |r| {
        Ok(PortfolioTxRow {
            folio_no: r.get(0)?, amc_name: r.get(1)?, isin: r.get(2)?, scheme_code: r.get(3)?, fund_name: r.get(4)?,
            category: r.get(5)?, tx_date: r.get(6)?, tx_type: r.get(7)?, description: r.get(8)?,
            units: r.get(9)?, nav: r.get(10)?, gross_amount: r.get(11)?, stamp_duty: r.get(12)?,
            stt: r.get(13)?, net_amount: r.get(14)?, balance_units: r.get(15)?,
            tx_fingerprint: r.get(16)?, reversed_tx_fingerprint: r.get(17)?,
        })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
pub fn has_reversal_keyword(tx: &PortfolioTxRow) -> bool {
    crate::utils::is_reversal_description(&tx.tx_type, &tx.description)
}

pub fn is_reversal_candidate(tx: &PortfolioTxRow, tx_date: NaiveDate, fifo_lots: &VecDeque<FifoLot>) -> bool {
    if tx.units >= -1e-9 { return false; }
    if tx.reversed_tx_fingerprint.as_deref().is_some_and(|s| !s.is_empty()) { return true; }
    if has_reversal_keyword(tx) { return true; }
    let cfg = PortfolioConfig::load();
    let window = cfg.reversal_match_window_days.max(1);
    let (neg_u, neg_g) = (tx.units.abs(), tx.gross_amount.abs());
    fifo_lots.iter().rev().any(|l| (tx_date - l.purchase_date).num_days().abs() <= window && (l.units - neg_u).abs() <= cfg.reversal_unit_tolerance && (l.cost - neg_g).abs() <= cfg.reversal_amount_tolerance)
}

pub fn apply_reversal_to_fifo(fifo_lots: &mut VecDeque<FifoLot>, tx: &PortfolioTxRow) -> (f64, f64, Option<NaiveDate>) {
    let to_cancel = tx.units.abs();
    if to_cancel <= 1e-9 { return (0.0, 0.0, None); }
    if let Some(ref target_fp) = tx.reversed_tx_fingerprint
        && !target_fp.is_empty()
        && let Some(idx) = fifo_lots.iter().rposition(|l| l.tx_fingerprint == *target_fp)
    {
        let r = fifo_lots.remove(idx).unwrap();
        return (r.units, r.cost, Some(r.purchase_date));
    }
    let cfg = PortfolioConfig::load();
    let target_cost = tx.gross_amount.abs();
    let td_opt = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").ok();
    let win = cfg.reversal_match_window_days.max(1);
    if let Some(idx) = fifo_lots.iter().rposition(|l| (l.units - to_cancel).abs() <= cfg.reversal_unit_tolerance && (l.cost - target_cost).abs() <= cfg.reversal_amount_tolerance && td_opt.map_or(true, |td| (td - l.purchase_date).num_days().abs() <= win)) {
        let r = fifo_lots.remove(idx).unwrap();
        return (r.units, r.cost, Some(r.purchase_date));
    }
    (0.0, 0.0, None)
}

pub fn signed_tx_cashflow(tx: &PortfolioTxRow, tx_date: NaiveDate, all_txs: &[PortfolioTxRow], rev_window_days: i64) -> f64 {
    let linked = tx.reversed_tx_fingerprint.as_deref().is_some_and(|s| !s.is_empty())
        || (!tx.tx_fingerprint.is_empty() && all_txs.iter().any(|o| o.reversed_tx_fingerprint.as_deref() == Some(tx.tx_fingerprint.as_str())));
    let is_rev = linked || has_reversal_keyword(tx) || (tx.units < -1e-9 && all_txs.iter().any(|o| {
        o.folio_no == tx.folio_no && o.isin.eq_ignore_ascii_case(&tx.isin) && o.units > 1e-9
            && (o.units - tx.units.abs()).abs() <= 1e-4 && (o.gross_amount.abs() - tx.gross_amount.abs()).abs() <= 1.0
            && NaiveDate::parse_from_str(o.tx_date.trim(), "%Y-%m-%d").map(|od| (tx_date - od).num_days().abs() <= rev_window_days).unwrap_or(false)
    }));
    if is_rev && tx.units < 0.0 { tx.gross_amount.abs() }
    else if tx.units > 0.0 { -tx.gross_amount.abs() }
    else if tx.units < 0.0 || tx.tx_type.eq_ignore_ascii_case("DIVIDEND") { tx.net_amount.abs() }
    else { -tx.gross_amount.abs() }
}

pub fn parse_category(raw: &str) -> Category {
    match raw.trim().to_lowercase().as_str() {
        "equity" => Category::Equity,
        "debt" => Category::Debt,
        "hybrid" => Category::Hybrid,
        _ => Category::Other,
    }
}
