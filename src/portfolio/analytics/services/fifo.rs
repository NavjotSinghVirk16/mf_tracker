use crate::portfolio::{config::PortfolioConfig, models::analytics::Category};
use chrono::NaiveDate;
use rusqlite::Connection;
use std::collections::VecDeque;

#[derive(Debug, Clone)]
pub struct PortfolioTxRow {
    pub folio_no: String, pub isin: String, pub scheme_code: Option<i64>,
    pub fund_name: String, pub category: String, pub tx_date: String,
    pub tx_type: String, pub description: String, pub units: f64,
    pub nav: f64, pub gross_amount: f64, pub stamp_duty: f64, pub stt: f64, pub net_amount: f64,
    pub balance_units: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct FifoLot {
    pub purchase_date: NaiveDate,
    pub purchase_nav: f64,
    pub units: f64,
    pub cost: f64,
    pub is_synthetic: bool,
}

pub fn load_all_portfolio_transactions(conn: &Connection) -> Result<Vec<PortfolioTxRow>, String> {
    let mut stmt = conn.prepare(
        "SELECT f.folio_no, t.isin, t.scheme_code, t.fund_name, t.category, t.tx_date, t.tx_type, t.description, t.units, t.nav, t.gross_amount, t.stamp_duty, t.stt, t.net_amount, t.balance_units
         FROM transactions t JOIN folios f ON f.id = t.folio_id
         ORDER BY t.tx_date ASC, CASE WHEN t.units > 0 THEN 0 WHEN t.units = 0 THEN 1 ELSE 2 END ASC, t.id ASC"
    ).map_err(|e| format!("Failed preparing portfolio query: {e}"))?;
    let rows = stmt.query_map([], |r| {
        Ok(PortfolioTxRow {
            folio_no: r.get(0)?, isin: r.get(1)?, scheme_code: r.get(2)?, fund_name: r.get(3)?,
            category: r.get(4)?, tx_date: r.get(5)?, tx_type: r.get(6)?, description: r.get(7)?,
            units: r.get(8)?, nav: r.get(9)?, gross_amount: r.get(10)?, stamp_duty: r.get(11)?,
            stt: r.get(12)?, net_amount: r.get(13)?, balance_units: r.get(14)?,
        })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
pub fn has_reversal_keyword(tx: &PortfolioTxRow) -> bool {
    crate::utils::is_reversal_description(&tx.tx_type, &tx.description)
}

pub fn is_reversal_candidate(tx: &PortfolioTxRow, tx_date: NaiveDate, fifo_lots: &VecDeque<FifoLot>) -> bool {
    if tx.units >= -1e-9 { return false; }
    if has_reversal_keyword(tx) { return true; }
    let window = PortfolioConfig::load().reversal_match_window_days.max(1);
    let (neg_u, neg_g) = (tx.units.abs(), tx.gross_amount.abs());
    fifo_lots.iter().rev().any(|l| (tx_date - l.purchase_date).num_days().abs() <= window && (l.units - neg_u).abs() <= 1e-4 && (l.cost - neg_g).abs() <= 1.00)
}

pub fn apply_reversal_to_fifo(fifo_lots: &mut VecDeque<FifoLot>, tx: &PortfolioTxRow) -> (f64, f64, Option<NaiveDate>) {
    let mut to_cancel = tx.units.abs();
    if to_cancel <= 1e-9 { return (0.0, 0.0, None); }
    let target_cost = tx.gross_amount.abs();
    let td_opt = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").ok();

    if let Some(idx) = fifo_lots.iter().rposition(|l| (l.units - to_cancel).abs() <= 1e-4 && (l.cost - target_cost).abs() <= 1.00 && td_opt.map_or(true, |td| (td - l.purchase_date).num_days().abs() <= 30)) {
        let r = fifo_lots.remove(idx).unwrap();
        return (r.units, r.cost, Some(r.purchase_date));
    }
    if let Some(idx) = fifo_lots.iter().rposition(|l| (l.units - to_cancel).abs() <= 1e-4) {
        let r = fifo_lots.remove(idx).unwrap();
        return (r.units, r.cost, Some(r.purchase_date));
    }
    let (mut cu, mut cc, mut md) = (0.0, 0.0, None);
    while to_cancel > 1e-9 {
        let Some(front) = fifo_lots.front_mut() else { break };
        if md.is_none() { md = Some(front.purchase_date); }
        if front.units <= to_cancel + 1e-9 {
            cu += front.units; cc += front.cost; to_cancel = (to_cancel - front.units).max(0.0); fifo_lots.pop_front();
        } else {
            let f = to_cancel / front.units; let cp = front.cost * f;
            cu += to_cancel; cc += cp; front.units -= to_cancel; front.cost -= cp; to_cancel = 0.0;
        }
    }
    (cu, cc, md)
}
pub fn signed_tx_cashflow(tx: &PortfolioTxRow, tx_date: NaiveDate, all_txs: &[PortfolioTxRow], rev_window_days: i64) -> f64 {
    let is_rev = has_reversal_keyword(tx) || (tx.units < -1e-9 && all_txs.iter().any(|o| {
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
