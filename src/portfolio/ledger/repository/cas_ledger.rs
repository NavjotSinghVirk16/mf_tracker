use crate::state::{
    CasIdentityMismatch, CasImportBatchStats, CasImportHistoryItem, CasLedgerTx,
    CasUnreconciledHolding, PortfolioLedgerProvider,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tracing::info;

pub struct DirectPortfolioLedgerProvider;

pub fn compute_cas_tx_fingerprint(tx: &CasLedgerTx, occ: usize) -> String {
    let raw_amt = if tx.units > 0.0 { tx.net_amount } else { tx.gross_amount };
    let inst = crate::utils::extract_installment_marker(&tx.description);
    crate::utils::compute_canonical_tx_fingerprint(
        &tx.folio_no,
        &tx.isin,
        &tx.tx_date,
        &tx.tx_type,
        tx.units,
        raw_amt,
        &inst,
        occ,
    )
}
impl PortfolioLedgerProvider for DirectPortfolioLedgerProvider {
    fn detect_identity_mismatches(
        &self,
        port_conn: &Connection,
        profile_name: &str,
        profile_email: &str,
        cas_name: &str,
        cas_email: &str,
        cas_pans: &[String],
    ) -> Vec<CasIdentityMismatch> {
        let mut out = Vec::new();
        let norm = |s: &str| {
            s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
        };
        let mut names: Vec<String> = if profile_name.trim().is_empty() {
            Vec::new()
        } else {
            vec![profile_name.trim().into()]
        };
        if let Ok(mut st) = port_conn
            .prepare("SELECT DISTINCT investor_name FROM folios WHERE TRIM(investor_name) != ''")
            && let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0))
        {
            for n in rows.flatten() {
                if !names.iter().any(|x| norm(x) == norm(&n)) {
                    names.push(n);
                }
            }
        }
        if !cas_name.trim().is_empty()
            && !names.is_empty()
            && !names.iter().any(|n| norm(n) == norm(cas_name))
        {
            out.push(CasIdentityMismatch {
                field: "Investor Name".into(),
                existing_value: names.join(" / "),
                cas_value: cas_name.trim().into(),
            });
        }
        if !cas_email.trim().is_empty()
            && !profile_email.trim().is_empty()
            && norm(cas_email) != norm(profile_email)
        {
            out.push(CasIdentityMismatch {
                field: "Email Address".into(),
                existing_value: profile_email.trim().into(),
                cas_value: cas_email.trim().into(),
            });
        }
        let pans: Vec<String> = port_conn
            .prepare("SELECT DISTINCT UPPER(TRIM(pan)) FROM folios WHERE TRIM(pan) != ''")
            .ok()
            .and_then(|mut st| st.query_map([], |r| r.get::<_, String>(0)).ok().map(|r| r.flatten().collect()))
            .unwrap_or_default();
        if !pans.is_empty() {
            for p in cas_pans {
                let up = p.trim().to_uppercase();
                if !up.is_empty() && !pans.contains(&up) {
                    out.push(CasIdentityMismatch { field: "PAN".into(), existing_value: pans.join(", "), cas_value: up });
                }
            }
        }
        out
    }
    fn get_prior_units_and_cost(
        &self,
        port_conn: &Connection,
        folio_no: &str,
        isin: &str,
        before_date: &str,
    ) -> (f64, f64) {
        let f_clean = folio_no.trim();
        let i_clean = isin.trim().to_uppercase();
        let prior_u: f64 = port_conn
            .query_row(
                "SELECT COALESCE(SUM(t.units), 0.0) FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE f.folio_no = ?1 AND t.isin = ?2 AND t.tx_date < ?3 AND t.tx_type != 'OPENING_BALANCE'",
                params![f_clean, i_clean, before_date],

                |r| r.get(0),
            )
            .unwrap_or(0.0);
        let prior_cost: f64 = port_conn
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN t.units > 0 THEN t.gross_amount ELSE -t.gross_amount END), 0.0) FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE f.folio_no = ?1 AND t.isin = ?2 AND t.tx_date < ?3 AND t.tx_type != 'OPENING_BALANCE'",
                params![f_clean, i_clean, before_date],

                |r| r.get(0),
            )
            .unwrap_or(0.0);
        (prior_u, prior_cost)
    }
    fn import_cas_batch(
        &self,
        port_conn: &mut Connection,
        file_name: &str,
        investor_name: &str,
        investor_email: &str,
        statement_from: &str,
        statement_to: &str,
        raw_pdf_bytes: &[u8],
        transactions: &[CasLedgerTx],
    ) -> Result<CasImportBatchStats, String> {
        let mut fh = Sha256::new();
        fh.update(raw_pdf_bytes);
        let file_hash = hex::encode(fh.finalize());
        let inv_name = if investor_name.trim().is_empty() {
            transactions.iter().map(|t| t.investor_name.trim()).find(|s| !s.is_empty()).unwrap_or("")
        } else { investor_name.trim() };
        let inv_pan = transactions.iter().map(|t| t.pan.trim().to_uppercase()).find(|s| !s.is_empty()).unwrap_or_default();
        let tx = port_conn.transaction().map_err(|e| format!("Failed starting portfolio tx: {e}"))?;
        let (mut inserted_count, mut skipped_duplicates) = (0usize, 0usize);
        let mut occ_map: HashMap<String, usize> = HashMap::new();
        tx.execute(
            "INSERT INTO cas_imports (file_name, investor_name, investor_email, investor_pan, statement_from, statement_to, file_hash, inserted_count, skipped_count) VALUES (?1,?2,?3,?4,?5,?6,?7,0,0)",
            params![file_name.trim(), inv_name, investor_email.trim(), inv_pan, statement_from, statement_to, file_hash],
        ).map_err(|e| format!("Failed creating cas_imports row: {e}"))?;
        let import_id = tx.last_insert_rowid();
        {
            let mut upsert_folio = tx.prepare_cached(
                "INSERT INTO folios (folio_no, amc_id, amc_name, registrar, investor_name, pan, kyc_status, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,datetime('now'))
                 ON CONFLICT(folio_no, amc_id) DO UPDATE SET amc_name=CASE WHEN folios.amc_name='' AND excluded.amc_name!='' THEN excluded.amc_name ELSE folios.amc_name END, registrar=CASE WHEN excluded.registrar!='' THEN excluded.registrar ELSE folios.registrar END, investor_name=CASE WHEN excluded.investor_name!='' THEN excluded.investor_name ELSE folios.investor_name END, pan=CASE WHEN excluded.pan!='' THEN excluded.pan ELSE folios.pan END, kyc_status=CASE WHEN excluded.kyc_status!='' THEN excluded.kyc_status ELSE folios.kyc_status END, updated_at=datetime('now')",
            ).map_err(|e| e.to_string())?;
            let mut sel_folio = tx.prepare_cached("SELECT id FROM folios WHERE folio_no = ?1 AND amc_id = ?2").map_err(|e| e.to_string())?;
            let mut ins_tx = tx.prepare_cached(
                "INSERT OR IGNORE INTO transactions (folio_id, amc_id, isin, scheme_code, fund_name, category, tx_date, tx_type, description, units, nav, gross_amount, stamp_duty, stt, net_amount, balance_units, cas_import_id, tx_fingerprint)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
            ).map_err(|e| e.to_string())?;
            for item in transactions {
                let (fc, ac, aid) = (item.folio_no.trim(), item.amc_name.trim(), item.amc_id);
                upsert_folio.execute(params![fc, aid, ac, item.registrar.trim(), item.investor_name.trim(), item.pan.trim(), item.kyc_status.trim()]).map_err(|e| e.to_string())?;
                let folio_id: i64 = sel_folio.query_row(params![fc, aid], |r| r.get(0)).map_err(|e| e.to_string())?;
                let isin_up = item.isin.trim().to_uppercase();
                let raw_amt = if item.units > 0.0 { item.net_amount } else { item.gross_amount };
                let inst = crate::utils::extract_installment_marker(&item.description);
                let base = format!(
                    "{}|{}|{}|{}|{:.4}|{:.2}|{}",
                    fc.to_uppercase(), isin_up, item.tx_date.trim(), item.tx_type.trim().to_uppercase(),
                    item.units, raw_amt, inst
                );
                let occ = occ_map.entry(base).or_insert(0);
                let fp = compute_cas_tx_fingerprint(item, *occ);
                *occ += 1;
                let rows = ins_tx.execute(params![
                    folio_id, aid, isin_up, item.scheme_code, item.fund_name.trim(), item.category.trim(),
                    item.tx_date.trim(), item.tx_type.trim().to_uppercase(), item.description.trim(),
                    item.units, item.nav, item.gross_amount, item.stamp_duty, item.stt,
                    item.net_amount, item.balance_units, import_id, fp
                ]).map_err(|e| e.to_string())?;
                if rows == 1 { inserted_count += 1; } else { skipped_duplicates += 1; }
            }
            let _ = tx.execute(
                "DELETE FROM transactions WHERE tx_type = 'OPENING_BALANCE' AND EXISTS (
                    SELECT 1 FROM transactions t_prev WHERE t_prev.folio_id IN (SELECT f2.id FROM folios f2 WHERE f2.folio_no = (SELECT f1.folio_no FROM folios f1 WHERE f1.id = transactions.folio_id))
                    AND t_prev.isin = transactions.isin AND t_prev.tx_type != 'OPENING_BALANCE' AND t_prev.tx_date <= transactions.tx_date
                 ) AND ABS(COALESCE(balance_units, units) - COALESCE((
                    SELECT SUM(t2.units) FROM transactions t2 WHERE t2.folio_id IN (SELECT f2.id FROM folios f2 WHERE f2.folio_no = (SELECT f1.folio_no FROM folios f1 WHERE f1.id = transactions.folio_id))
                    AND t2.isin = transactions.isin AND t2.tx_type != 'OPENING_BALANCE' AND t2.tx_date <= transactions.tx_date
                 ), 0.0)) <= 0.005",
                [],
            );
        }
        tx.execute(
            "UPDATE cas_imports SET inserted_count = ?1, skipped_count = ?2 WHERE id = ?3",
            params![inserted_count as i64, skipped_duplicates as i64, import_id],
        ).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        info!(%statement_from, %statement_to, inserted_count, skipped_duplicates, "Committed CAS import via PortfolioLedgerProvider");
        Ok(CasImportBatchStats { total_parsed: transactions.len(), inserted_count, skipped_duplicates })
    }
    fn find_unreconciled_holdings(&self, port_conn: &Connection, tolerance: f64) -> Result<Vec<CasUnreconciledHolding>, String> {
        let tol = tolerance.max(0.0);
        let mut stmt = port_conn.prepare(
            "SELECT f.folio_no, t.isin, t.fund_name, ROUND(SUM(t.units), 4) AS calc_u,
                    ROUND((SELECT t2.balance_units FROM transactions t2 WHERE t2.folio_id = t.folio_id AND t2.isin = t.isin ORDER BY t2.tx_date DESC, t2.id DESC LIMIT 1), 4) AS cas_bal
             FROM transactions t JOIN folios f ON f.id = t.folio_id GROUP BY t.folio_id, t.isin HAVING cas_bal IS NOT NULL AND ABS(calc_u - cas_bal) > ?1",
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![tol], |r| {
            Ok(CasUnreconciledHolding {
                folio_no: r.get(0)?, isin: r.get(1)?, fund_name: r.get(2)?,
                calculated_units: r.get(3)?, cas_printed_balance: r.get(4)?,
            })
        }).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    fn list_cas_imports(&self, port_conn: &Connection, limit: usize) -> Result<Vec<CasImportHistoryItem>, String> {
        let lim = limit.max(1) as i64;
        let mut stmt = port_conn.prepare(
            "SELECT c.id, c.file_name, c.investor_name, c.investor_email, c.investor_pan, c.statement_from, c.statement_to, c.inserted_count, c.skipped_count, (SELECT COUNT(*) FROM transactions t WHERE t.cas_import_id = c.id), c.imported_at FROM cas_imports c ORDER BY c.id DESC LIMIT ?1"
        ).map_err(|e| e.to_string())?;
        let rows = stmt.query_map(params![lim], |r| {
            Ok(CasImportHistoryItem {
                id: r.get(0)?, file_name: r.get(1)?, investor_name: r.get(2)?, investor_email: r.get(3)?, investor_pan: r.get(4)?,
                statement_from: r.get(5)?, statement_to: r.get(6)?, inserted_count: r.get(7)?, skipped_count: r.get(8)?,
                active_tx_count: r.get(9)?, imported_at: r.get(10)?,
            })
        }).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }
    fn undo_cas_import(&self, port_conn: &mut Connection, import_id: i64) -> Result<(usize, String, String), String> {
        let (from_dt, to_dt): (String, String) = port_conn
            .query_row("SELECT statement_from, statement_to FROM cas_imports WHERE id = ?1", params![import_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional().map_err(|e| e.to_string())?
            .ok_or_else(|| format!("CAS import #{import_id} not found"))?;
        let tx = port_conn.transaction().map_err(|e| e.to_string())?;
        let deleted = tx.execute("DELETE FROM transactions WHERE cas_import_id = ?1", params![import_id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM cas_imports WHERE id = ?1", params![import_id]).map_err(|e| e.to_string())?;
        let _ = tx.execute("DELETE FROM folios WHERE id NOT IN (SELECT DISTINCT folio_id FROM transactions)", []);
        tx.commit().map_err(|e| e.to_string())?;
        Ok((deleted, from_dt, to_dt))
    }
}
