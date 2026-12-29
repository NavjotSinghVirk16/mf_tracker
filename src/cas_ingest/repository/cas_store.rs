use crate::cas_ingest::config::CasIngestConfig;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tracing::info;

#[derive(Debug, Clone)]
pub struct CasTransactionInput {
    pub folio_no: String,
    pub amc_name: String,
    pub registrar: String,
    pub investor_name: String,
    pub pan: String,
    pub kyc_status: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub tx_date: String,
    pub tx_type: String,
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
    pub balance_units: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CasImportSummary {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct IdentityMismatch {
    pub field: String,
    pub existing_value: String,
    pub cas_value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnreconciledHolding {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub calculated_units: f64,
    pub cas_printed_balance: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CasImportRecordDto {
    pub id: i64,
    pub file_name: String,
    pub statement_from: String,
    pub statement_to: String,
    pub inserted_count: i64,
    pub skipped_count: i64,
    pub active_tx_count: i64,
    pub imported_at: String,
}
pub fn compute_tx_fingerprint(tx: &CasTransactionInput, occ: usize) -> String {
    crate::utils::compute_canonical_tx_fingerprint(
        &tx.folio_no,
        &tx.isin,
        &tx.tx_date,
        &tx.tx_type,
        tx.units,
        tx.gross_amount,
        tx.stamp_duty,
        tx.stt,
        occ,
    )
}

pub fn import_cas_transactions_named(
    conn: &mut Connection,
    file_name: &str,
    statement_from: &str,
    statement_to: &str,
    raw_pdf_bytes: &[u8],
    transactions: &[CasTransactionInput],
) -> Result<CasImportSummary, String> {
    let mut fh = Sha256::new();
    fh.update(raw_pdf_bytes);
    let file_hash = hex::encode(fh.finalize());

    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed starting portfolio tx: {e}"))?;
    let (mut inserted_count, mut skipped_duplicates) = (0usize, 0usize);
    let mut occ_map: HashMap<String, usize> = HashMap::new();

    tx.execute(
        "INSERT INTO cas_imports (file_name, statement_from, statement_to, file_hash, inserted_count, skipped_count) VALUES (?1,?2,?3,?4,0,0)",
        params![file_name.trim(), statement_from, statement_to, file_hash],
    ).map_err(|e| format!("Failed creating cas_imports row: {e}"))?;
    let import_id = tx.last_insert_rowid();
    {
        let mut upsert_folio = tx.prepare_cached(
            "INSERT INTO folios (folio_no, amc_name, registrar, investor_name, pan, kyc_status, updated_at) VALUES (?1,?2,?3,?4,?5,?6,datetime('now'))
             ON CONFLICT(folio_no, amc_name) DO UPDATE SET registrar=CASE WHEN excluded.registrar!='' THEN excluded.registrar ELSE folios.registrar END, investor_name=CASE WHEN excluded.investor_name!='' THEN excluded.investor_name ELSE folios.investor_name END, pan=CASE WHEN excluded.pan!='' THEN excluded.pan ELSE folios.pan END, kyc_status=CASE WHEN excluded.kyc_status!='' THEN excluded.kyc_status ELSE folios.kyc_status END, updated_at=datetime('now')"
        ).map_err(|e| e.to_string())?;
        let mut sel_folio = tx
            .prepare_cached("SELECT id FROM folios WHERE folio_no = ?1 AND amc_name = ?2")
            .map_err(|e| e.to_string())?;
        let mut ins_tx = tx.prepare_cached(
            "INSERT OR IGNORE INTO transactions (folio_id, isin, scheme_code, fund_name, category, tx_date, tx_type, description, units, nav, gross_amount, stamp_duty, stt, net_amount, balance_units, cas_import_id, tx_fingerprint)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)"
        ).map_err(|e| e.to_string())?;

        for item in transactions {
            let (fc, ac) = (item.folio_no.trim(), item.amc_name.trim());
            upsert_folio
                .execute(params![
                    fc,
                    ac,
                    item.registrar.trim(),
                    item.investor_name.trim(),
                    item.pan.trim(),
                    item.kyc_status.trim()
                ])
                .map_err(|e| e.to_string())?;
            let folio_id: i64 = sel_folio
                .query_row(params![fc, ac], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            let isin_up = item.isin.trim().to_uppercase();
            
            let base = format!(
                "{}|{}|{}|{}|{:.4}|{:.2}|{:.2}|{:.2}",
                fc.to_uppercase(),
                isin_up,
                item.tx_date.trim(),
                item.tx_type.trim().to_uppercase(),
                item.units,
                item.gross_amount,
                item.stamp_duty,
                item.stt
            );
            let occ = occ_map.entry(base).or_insert(0);
            let fp = compute_tx_fingerprint(item, *occ);
            *occ += 1;
            let rows = ins_tx
                .execute(params![
                    folio_id,
                    isin_up,
                    item.scheme_code,
                    item.fund_name.trim(),
                    item.category.trim(),
                    item.tx_date.trim(),
                    item.tx_type.trim().to_uppercase(),
                    item.description.trim(),
                    item.units,
                    item.nav,
                    item.gross_amount,
                    item.stamp_duty,
                    item.stt,
                    item.net_amount,
                    item.balance_units,
                    import_id,
                    fp
                ])
                .map_err(|e| e.to_string())?;
            if rows == 1 {
                inserted_count += 1;
            } else {
                skipped_duplicates += 1;
            }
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
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    info!(%statement_from, %statement_to, inserted_count, skipped_duplicates, "Committed CAS import");
    Ok(CasImportSummary {
        total_parsed: transactions.len(),
        inserted_count,
        skipped_duplicates,
    })
}
pub fn find_unreconciled_holdings(conn: &Connection) -> Result<Vec<UnreconciledHolding>, String> {
    let tol = CasIngestConfig::load().reconciliation_tolerance.max(0.0);
    let mut stmt = conn.prepare(
        "SELECT f.folio_no, t.isin, t.fund_name, ROUND(SUM(t.units), 4) AS calc_u,
                ROUND((SELECT t2.balance_units FROM transactions t2 WHERE t2.folio_id = t.folio_id AND t2.isin = t.isin ORDER BY t2.tx_date DESC, t2.id DESC LIMIT 1), 4) AS cas_bal
         FROM transactions t JOIN folios f ON f.id = t.folio_id GROUP BY t.folio_id, t.isin HAVING cas_bal IS NOT NULL AND ABS(calc_u - cas_bal) > ?1"
    ).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![tol], |r| {
            Ok(UnreconciledHolding {
                folio_no: r.get(0)?,
                isin: r.get(1)?,
                fund_name: r.get(2)?,
                calculated_units: r.get(3)?,
                cas_printed_balance: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn detect_cas_identity_mismatches(
    conn: &Connection,
    profile_name: &str,
    profile_email: &str,
    cas_name: &str,
    cas_email: &str,
    cas_pans: &[String],
) -> Vec<IdentityMismatch> {
    let mut out = Vec::new();
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut names: Vec<String> = if profile_name.trim().is_empty() {
        Vec::new()
    } else {
        vec![profile_name.trim().into()]
    };
    if let Ok(mut st) =
        conn.prepare("SELECT DISTINCT investor_name FROM folios WHERE TRIM(investor_name) != ''")
    {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            for n in rows.flatten() {
                if !names.iter().any(|x| norm(x) == norm(&n)) {
                    names.push(n);
                }
            }
        }
    }
    if !cas_name.trim().is_empty()
        && !names.is_empty()
        && !names.iter().any(|n| norm(n) == norm(cas_name))
    {
        out.push(IdentityMismatch {
            field: "Investor Name".into(),
            existing_value: names.join(" / "),
            cas_value: cas_name.trim().into(),
        });
    }
    if !cas_email.trim().is_empty()
        && !profile_email.trim().is_empty()
        && norm(cas_email) != norm(profile_email)
    {
        out.push(IdentityMismatch {
            field: "Email Address".into(),
            existing_value: profile_email.trim().into(),
            cas_value: cas_email.trim().into(),
        });
    }
    let pans: Vec<String> = conn
        .prepare("SELECT DISTINCT UPPER(TRIM(pan)) FROM folios WHERE TRIM(pan) != ''")
        .ok()
        .and_then(|mut st| {
            st.query_map([], |r| r.get::<_, String>(0))
                .ok()
                .map(|r| r.flatten().collect())
        })
        .unwrap_or_default();
    if !pans.is_empty() {
        for p in cas_pans {
            let up = p.trim().to_uppercase();
            if !up.is_empty() && !pans.contains(&up) {
                out.push(IdentityMismatch {
                    field: "PAN".into(),
                    existing_value: pans.join(", "),
                    cas_value: up,
                });
            }
        }
    }
    out
}

pub fn list_cas_imports(conn: &Connection) -> Result<Vec<CasImportRecordDto>, String> {
    let limit = CasIngestConfig::load().history_limit.max(1) as i64;
    let mut stmt = conn.prepare("SELECT c.id, c.file_name, c.statement_from, c.statement_to, c.inserted_count, c.skipped_count, (SELECT COUNT(*) FROM transactions t WHERE t.cas_import_id = c.id), c.imported_at FROM cas_imports c ORDER BY c.id DESC LIMIT ?1").map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![limit], |r| {
            Ok(CasImportRecordDto {
                id: r.get(0)?,
                file_name: r.get(1)?,
                statement_from: r.get(2)?,
                statement_to: r.get(3)?,
                inserted_count: r.get(4)?,
                skipped_count: r.get(5)?,
                active_tx_count: r.get(6)?,
                imported_at: r.get(7)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn undo_cas_import_by_id(
    conn: &mut Connection,
    import_id: i64,
) -> Result<(usize, String, String), String> {
    let (from_dt, to_dt): (String, String) = conn
        .query_row(
            "SELECT statement_from, statement_to FROM cas_imports WHERE id = ?1",
            params![import_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("CAS import #{import_id} not found"))?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let deleted = tx
        .execute(
            "DELETE FROM transactions WHERE cas_import_id = ?1",
            params![import_id],
        )
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM cas_imports WHERE id = ?1", params![import_id])
        .map_err(|e| e.to_string())?;
    let _ = tx.execute(
        "DELETE FROM folios WHERE id NOT IN (SELECT DISTINCT folio_id FROM transactions)",
        [],
    );
    tx.commit().map_err(|e| e.to_string())?;
    Ok((deleted, from_dt, to_dt))
}
