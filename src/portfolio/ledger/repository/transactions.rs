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

pub fn compute_fingerprint_parts(folio: &str, isin: &str, date: &str, tx_type: &str, units: f64, gross: f64, _stamp: f64, _stt: f64, occ: usize) -> String {
    crate::utils::compute_canonical_tx_fingerprint(folio, isin, date, tx_type, units, gross, "", occ)
}
pub fn query_transactions(conn: &Connection, days: Option<i64>, from_date: Option<&str>, to_date: Option<&str>, isin: Option<&str>, folio: Option<&str>) -> Result<Vec<TransactionRow>, String> {
    let cutoff_str = match days {
        Some(d) if d > 0 => Some((crate::utils::today_configured_tz() - chrono::Duration::days(d)).format("%Y-%m-%d").to_string()),
        _ => None,
    };
    let mut stmt = conn.prepare(
        "SELECT t.id, f.folio_no, f.amc_name, t.isin, t.scheme_code, t.fund_name, t.category, t.tx_date, t.tx_type, t.description, t.units, t.nav, t.gross_amount, t.stamp_duty, t.stt, t.net_amount, t.balance_units
         FROM transactions t JOIN folios f ON f.id = t.folio_id
         WHERE t.review_status = 'confirmed' AND (?1 IS NULL OR t.tx_date >= ?1) AND (?2 IS NULL OR t.tx_date >= ?2) AND (?3 IS NULL OR t.tx_date <= ?3) AND (?4 IS NULL OR t.isin = UPPER(TRIM(?4))) AND (?5 IS NULL OR f.folio_no = TRIM(?5))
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

#[derive(Debug, Clone, Serialize)]
pub struct PendingReviewCandidate {
    pub id: i64, pub tx_fingerprint: String, pub tx_date: String, pub tx_type: String,
    pub units: f64, pub nav: f64, pub gross_amount: f64, pub net_amount: f64, pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotTabDto {
    pub tx_id: i64,
    pub page_no: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingReviewItem {
    pub id: i64, pub folio_no: String, pub isin: String, pub fund_name: String,
    pub tx_date: String, pub tx_type: String, pub description: String,
    pub units: f64, pub nav: f64, pub gross_amount: f64, pub net_amount: f64,
    pub review_status: String, pub review_reason: String, pub confidence_level: String,
    pub has_snapshot: bool, pub snapshot_pages: Vec<SnapshotTabDto>,
    pub preselected_fingerprint: Option<String>, pub candidates: Vec<PendingReviewCandidate>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveReviewInput {
    pub action: String,
    #[serde(default)]
    pub matched_tx_fingerprint: Option<String>,
}

pub fn list_pending_reviews(conn: &Connection) -> Result<Vec<PendingReviewItem>, String> {
    let win = crate::portfolio::config::PortfolioConfig::load().reversal_match_window_days.max(1);
    let mut st = conn.prepare(
        "SELECT t.id, t.folio_id, f.folio_no, t.isin, t.fund_name, t.tx_date, t.tx_type, t.description, t.units, t.nav, t.gross_amount, t.net_amount, t.review_status, t.review_reason, t.confidence_level, t.reversed_tx_fingerprint
         FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE t.review_status IN ('pending_review', 'hold')
         ORDER BY CASE t.review_status WHEN 'pending_review' THEN 0 ELSE 1 END ASC, CASE t.confidence_level WHEN 'high' THEN 0 WHEN 'medium' THEN 1 WHEN 'low' THEN 2 ELSE 3 END ASC, t.tx_date DESC, t.id DESC",
    ).map_err(|e| e.to_string())?;
    let mut cand_st = conn.prepare(
        "SELECT id, tx_fingerprint, tx_date, tx_type, units, nav, gross_amount, net_amount, description FROM transactions
         WHERE folio_id = ?1 AND isin = ?2 AND id != ?3 AND review_status = 'confirmed' AND ABS(julianday(?4) - julianday(tx_date)) <= ?5
         ORDER BY ABS(ABS(units) - ABS(?6)) ASC, ABS(julianday(?4) - julianday(tx_date)) ASC LIMIT 10",
    ).map_err(|e| e.to_string())?;
    let mut snap_st = conn.prepare("SELECT page_no FROM tx_review_snapshots WHERE tx_id = ?1 ORDER BY page_no ASC").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, String>(7)?, r.get::<_, f64>(8)?, r.get::<_, f64>(9)?, r.get::<_, f64>(10)?, r.get::<_, f64>(11)?, r.get::<_, String>(12)?, r.get::<_, String>(13)?, r.get::<_, String>(14)?, r.get::<_, Option<String>>(15)?))).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let cands: Vec<PendingReviewCandidate> = cand_st.query_map(params![row.1, row.3, row.0, row.5, win, row.8], |c| Ok(PendingReviewCandidate { id: c.get(0)?, tx_fingerprint: c.get(1)?, tx_date: c.get(2)?, tx_type: c.get(3)?, units: c.get(4)?, nav: c.get(5)?, gross_amount: c.get(6)?, net_amount: c.get(7)?, description: c.get(8)? })).map_err(|e| e.to_string())?.flatten().collect();
        let mut by_page: std::collections::BTreeMap<i64, (i64, Vec<String>)> = std::collections::BTreeMap::new();
        for p in snap_st.query_map([row.0], |s| s.get::<_, i64>(0)).map_err(|e| e.to_string())?.flatten() {
            by_page.entry(p).or_insert_with(|| (row.0, Vec::new())).1.push("Suspected".to_string());
        }
        for c in &cands {
            for p in snap_st.query_map([c.id], |s| s.get::<_, i64>(0)).map_err(|e| e.to_string())?.flatten() {
                let tag = format!("Match {}", c.tx_date);
                let ent = by_page.entry(p).or_insert_with(|| (c.id, Vec::new()));
                if !ent.1.contains(&tag) { ent.1.push(tag); }
            }
        }
        let snapshot_pages: Vec<SnapshotTabDto> = by_page.into_iter().map(|(page_no, (tx_id, tags))| SnapshotTabDto {
            tx_id, page_no, label: if tags.is_empty() { format!("Pg {page_no}") } else { format!("Pg {page_no} ({})", tags.join(" • ")) },
        }).collect();
        let presel = row.15.or_else(|| cands.first().map(|c| c.tx_fingerprint.clone()));
        out.push(PendingReviewItem { id: row.0, folio_no: row.2, isin: row.3, fund_name: row.4, tx_date: row.5, tx_type: row.6, description: row.7, units: row.8, nav: row.9, gross_amount: row.10, net_amount: row.11, review_status: row.12, review_reason: row.13, confidence_level: row.14, has_snapshot: !snapshot_pages.is_empty(), snapshot_pages, preselected_fingerprint: presel, candidates: cands });
    }
    Ok(out)
}

pub fn resolve_review_tx(conn: &mut Connection, tx_id: i64, inp: &ResolveReviewInput) -> Result<String, TxMutationError> {
    let act = inp.action.trim().to_ascii_lowercase();
    let updated = match act.as_str() {
        "confirm_reversal" => {
            let fp = inp.matched_tx_fingerprint.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| TxMutationError::BadRequest("Select a matching transaction to link reversal".into()))?;
            conn.execute("UPDATE transactions SET tx_type = 'REVERSAL', reversed_tx_fingerprint = ?1, review_status = 'confirmed', review_reason = '' WHERE id = ?2", params![fp, tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))?
        }
        "confirm_genuine" => conn.execute("UPDATE transactions SET reversed_tx_fingerprint = NULL, review_status = 'confirmed', review_reason = '' WHERE id = ?1", params![tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))?,
        "missing_outside_cas" => conn.execute("UPDATE transactions SET review_status = 'hold', review_reason = 'missing_outside_cas_period' WHERE id = ?1", params![tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))?,
        "hold" | "later" => conn.execute("UPDATE transactions SET review_status = 'hold', review_reason = COALESCE(NULLIF(review_reason,''), 'deferred_by_user') WHERE id = ?1", params![tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))?,
        "delete" => conn.execute("DELETE FROM transactions WHERE id = ?1", params![tx_id]).map_err(|e| TxMutationError::Internal(e.to_string()))?,
        _ => return Err(TxMutationError::BadRequest("Unsupported review resolution action".into())),
    };
    if updated == 0 { return Err(TxMutationError::NotFound("Review item not found".into())); }
    if matches!(act.as_str(), "confirm_reversal" | "confirm_genuine" | "delete") {
        let _ = conn.execute("DELETE FROM tx_review_snapshots WHERE tx_id = ?1", params![tx_id]);
        if let Some(fp) = inp.matched_tx_fingerprint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let _ = conn.execute("DELETE FROM tx_review_snapshots WHERE tx_id IN (SELECT id FROM transactions WHERE tx_fingerprint = ?1)", params![fp]);
        }
    }
    Ok(act)
}

pub fn get_review_snapshot(conn: &Connection, tx_id: i64, page_opt: Option<i64>) -> Result<(String, Vec<u8>), TxMutationError> {
    match page_opt {
        Some(pg) => conn.query_row("SELECT image_mime, image_blob FROM tx_review_snapshots WHERE tx_id = ?1 AND page_no = ?2", params![tx_id, pg], |r| Ok((r.get(0)?, r.get(1)?))),
        None => conn.query_row("SELECT image_mime, image_blob FROM tx_review_snapshots WHERE tx_id = ?1 ORDER BY page_no ASC LIMIT 1", params![tx_id], |r| Ok((r.get(0)?, r.get(1)?))),
    }.map_err(|_| TxMutationError::NotFound("No PDF snapshot stored for this item".into()))
}
