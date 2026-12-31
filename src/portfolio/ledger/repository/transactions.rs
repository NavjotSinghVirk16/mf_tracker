use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use tracing::{debug, trace};

#[derive(Debug)]
pub enum TxMutationError {
    NotFound(String),
    BadRequest(String),
    Internal(String),
}

impl std::fmt::Display for TxMutationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) | Self::BadRequest(m) | Self::Internal(m) => write!(f, "{m}"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TransactionRow {
    pub id: i64, pub folio_no: String, pub amc_name: String, pub isin: String,
    pub scheme_code: Option<i64>, pub fund_name: String, pub category: String,
    pub tx_date: String, pub tx_type: String, pub description: String,
    pub units: f64, pub nav: f64, pub gross_amount: f64, pub stamp_duty: f64,
    pub stt: f64, pub net_amount: f64, pub balance_units: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManualTransactionInput {
    pub folio_no: String, #[serde(default)] pub amc_name: String, pub isin: String, pub fund_name: String,
    #[serde(default = "default_eq_cat")] pub category: String, pub tx_date: String, pub tx_type: String,
    #[serde(default)] pub description: String, pub units: f64, pub nav: f64, pub gross_amount: f64,
    #[serde(default)] pub stamp_duty: f64, #[serde(default)] pub stt: f64,
}
fn default_eq_cat() -> String { "Equity".to_string() }

pub fn compute_fingerprint_parts(folio: &str, isin: &str, date: &str, tx_type: &str, units: f64, gross: f64, stamp: f64, stt: f64, occ: usize) -> String {
    crate::utils::compute_canonical_tx_fingerprint(folio, isin, date, tx_type, units, gross, stamp, stt, occ)
}
pub fn query_transactions(conn: &Connection, days: Option<i64>, from_date: Option<&str>, to_date: Option<&str>, isin: Option<&str>, folio: Option<&str>) -> Result<Vec<TransactionRow>, String> {
    let cutoff_str = match days {
        Some(d) if d > 0 => Some((crate::utils::today_configured_tz() - chrono::Duration::days(d)).format("%Y-%m-%d").to_string()),
        _ => None,
    };
    let mut stmt = conn.prepare(
        "SELECT t.id, f.folio_no, f.amc_name, t.isin, t.scheme_code, t.fund_name, t.category, t.tx_date, t.tx_type, t.description, t.units, t.nav, t.gross_amount, t.stamp_duty, t.stt, t.net_amount, t.balance_units
         FROM transactions t JOIN folios f ON f.id = t.folio_id
         WHERE (?1 IS NULL OR t.tx_date >= ?1) AND (?2 IS NULL OR t.tx_date >= ?2) AND (?3 IS NULL OR t.tx_date <= ?3) AND (?4 IS NULL OR t.isin = UPPER(TRIM(?4))) AND (?5 IS NULL OR f.folio_no = TRIM(?5))
         ORDER BY t.tx_date DESC, t.id DESC"
    ).map_err(|e| format!("Failed preparing transactions query: {e}"))?;

    let rows = stmt.query_map(params![cutoff_str, from_date, to_date, isin, folio], |r| {
        Ok(TransactionRow {
            id: r.get(0)?, folio_no: r.get(1)?, amc_name: r.get(2)?, isin: r.get(3)?, scheme_code: r.get(4)?,
            fund_name: r.get(5)?, category: r.get(6)?, tx_date: r.get(7)?, tx_type: r.get(8)?, description: r.get(9)?,
            units: r.get(10)?, nav: r.get(11)?, gross_amount: r.get(12)?, stamp_duty: r.get(13)?, stt: r.get(14)?,
            net_amount: r.get(15)?, balance_units: r.get(16)?,
        })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

fn normalize_manual_amounts(inp: &ManualTransactionInput) -> Result<(f64, f64, f64), String> {
    if inp.folio_no.trim().is_empty() || inp.isin.trim().is_empty() || inp.fund_name.trim().is_empty() {
        return Err("Folio, ISIN, and Fund Name are required".into());
    }
    if chrono::NaiveDate::parse_from_str(inp.tx_date.trim(), "%Y-%m-%d").is_err() {
        return Err("Date must be YYYY-MM-DD".into());
    }
    let t = inp.tx_type.trim().to_ascii_lowercase();
    let is_out = matches!(t.as_str(), "redemption" | "switch-out" | "gift-out" | "transmission-out" | "reversal") || inp.units < 0.0;
    let (u_mag, g_mag) = (inp.units.abs(), inp.gross_amount.abs());
    if is_out { Ok((-u_mag, -g_mag, -((g_mag - inp.stt.abs()).max(0.0)))) }
    else if t == "dividend" { Ok((0.0, g_mag, (g_mag - inp.stt.abs()).max(0.0))) }
    else { Ok((u_mag, g_mag, (g_mag - inp.stamp_duty.abs()).max(0.0))) }
}
pub fn create_manual_transaction(conn: &mut Connection, inp: &ManualTransactionInput) -> Result<i64, TxMutationError> {
    let (units, gross, net) = normalize_manual_amounts(inp).map_err(TxMutationError::BadRequest)?;
    let folio_clean = inp.folio_no.trim();
    let amc_clean = if inp.amc_name.trim().is_empty() { inp.fund_name.split_whitespace().next().unwrap_or("Manual").to_string() } else { inp.amc_name.trim().to_string() };
    let occ: usize = conn.query_row(
        "SELECT COUNT(*) FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE UPPER(TRIM(f.folio_no)) = UPPER(?1) AND UPPER(TRIM(t.isin)) = UPPER(?2) AND t.tx_date = ?3 AND UPPER(TRIM(t.tx_type)) = UPPER(?4)",
        params![folio_clean, inp.isin.trim(), inp.tx_date.trim(), inp.tx_type.trim()], |r| r.get::<_, i64>(0),
    ).unwrap_or(0) as usize;
    let fp = compute_fingerprint_parts(folio_clean, &inp.isin, &inp.tx_date, &inp.tx_type, units, gross, inp.stamp_duty.abs(), inp.stt.abs(), occ);

    let tx = conn.transaction().map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let amc_id: i64 = tx.query_row("SELECT amc_id FROM folios WHERE folio_no = ?1 AND amc_id != 0 LIMIT 1", params![folio_clean], |r| r.get(0)).unwrap_or(0);
    tx.execute("INSERT INTO folios (folio_no, amc_id, amc_name, registrar, updated_at) VALUES (?1, ?2, ?3, 'MANUAL', datetime('now')) ON CONFLICT(folio_no, amc_id) DO UPDATE SET updated_at = datetime('now')", params![folio_clean, amc_id, amc_clean]).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let folio_id: i64 = tx.query_row("SELECT id FROM folios WHERE folio_no = ?1 AND amc_id = ?2", params![folio_clean, amc_id], |r| r.get(0)).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    tx.execute(
        "INSERT INTO transactions (folio_id, amc_id, isin, fund_name, category, tx_date, tx_type, description, units, nav, gross_amount, stamp_duty, stt, net_amount, tx_fingerprint) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![folio_id, amc_id, inp.isin.trim().to_uppercase(), inp.fund_name.trim(), inp.category.trim(), inp.tx_date.trim(), inp.tx_type.trim().to_uppercase(), inp.description.trim(), units, inp.nav, gross, inp.stamp_duty.abs(), inp.stt.abs(), net, fp],
    ).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let id = tx.last_insert_rowid();
    tx.commit().map_err(|e| TxMutationError::Internal(e.to_string()))?;
    trace!(tx_id = id, "Created manual transaction");
    Ok(id)
}

pub fn update_transaction(conn: &mut Connection, tx_id: i64, inp: &ManualTransactionInput) -> Result<(), TxMutationError> {
    let (units, gross, net) = normalize_manual_amounts(inp).map_err(TxMutationError::BadRequest)?;
    let (folio_clean, amc_clean) = (inp.folio_no.trim(), inp.amc_name.trim());
    let tx = conn.transaction().map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let amc_id: i64 = tx.query_row("SELECT amc_id FROM folios WHERE folio_no = ?1 AND amc_id != 0 LIMIT 1", params![folio_clean], |r| r.get(0)).unwrap_or(0);
    tx.execute("INSERT INTO folios (folio_no, amc_id, amc_name, registrar, updated_at) VALUES (?1, ?2, ?3, 'MANUAL', datetime('now')) ON CONFLICT(folio_no, amc_id) DO UPDATE SET updated_at = datetime('now')", params![folio_clean, amc_id, amc_clean]).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let folio_id: i64 = tx.query_row("SELECT id FROM folios WHERE folio_no = ?1 AND amc_id = ?2", params![folio_clean, amc_id], |r| r.get(0)).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    let rows = tx.execute(
        "UPDATE transactions SET folio_id=?1, amc_id=?2, isin=?3, scheme_code=NULL, fund_name=?4, category=?5, tx_date=?6, tx_type=?7, description=?8, units=?9, nav=?10, gross_amount=?11, stamp_duty=?12, stt=?13, net_amount=?14 WHERE id=?15",
        params![folio_id, amc_id, inp.isin.trim().to_uppercase(), inp.fund_name.trim(), inp.category.trim(), inp.tx_date.trim(), inp.tx_type.trim().to_uppercase(), inp.description.trim(), units, inp.nav, gross, inp.stamp_duty.abs(), inp.stt.abs(), net, tx_id],
    ).map_err(|e| TxMutationError::Internal(e.to_string()))?;
    if rows == 0 { return Err(TxMutationError::NotFound("Transaction not found".into())); }
    tx.commit().map_err(|e| TxMutationError::Internal(e.to_string()))?;
    debug!(tx_id, "Updated portfolio transaction");
    Ok(())
}

pub fn delete_transaction(conn: &mut Connection, tx_id: i64) -> Result<(), TxMutationError> {
    if conn.execute("DELETE FROM transactions WHERE id = ?1", params![tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))? == 0 {
        return Err(TxMutationError::NotFound("Transaction not found".into()));
    }
    Ok(())
}
