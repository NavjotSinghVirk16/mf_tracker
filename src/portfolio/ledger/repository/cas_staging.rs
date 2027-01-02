use super::cas_ledger::compute_cas_tx_fingerprint;
use crate::state::{
    CasIdentityMismatch, CasIdentityRuleDto, CasImportBatchStats, CasLedgerTx,
    PortfolioLedgerProvider, StagedCasGroupDto,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub fn normalize_identity_rule_key(cas_name: &str, cas_email: &str, cas_pans: &[String]) -> String {
    if let Some(p) = cas_pans.iter().map(|s| s.trim().to_uppercase()).find(|s| !s.is_empty()) {
        return format!("pan:{p}");
    }
    let n = cas_name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let e = cas_email.trim().to_lowercase();
    format!("id:{n}|{e}")
}

pub fn lookup_policy(conn: &Connection, cas_name: &str, cas_email: &str, cas_pans: &[String]) -> (String, String) {
    let key = normalize_identity_rule_key(cas_name, cas_email, cas_pans);
    let pol: String = conn
        .query_row("SELECT policy FROM cas_identity_rules WHERE rule_key = ?1", params![key], |r| r.get(0))
        .optional().ok().flatten()
        .unwrap_or_else(|| "pending".to_string());
    (key, pol)
}
pub fn stage_cas_batch_impl(
    conn: &mut Connection, source: &str, file_name: &str,
    investor_name: &str, investor_email: &str, investor_pan: &str,
    statement_from: &str, statement_to: &str, raw_pdf_bytes: &[u8],
    mismatches: &[CasIdentityMismatch], transactions: &[CasLedgerTx],
) -> Result<StagedCasGroupDto, String> {
    let pans = if investor_pan.trim().is_empty() { Vec::new() } else { vec![investor_pan.trim().to_uppercase()] };
    let rule_key = normalize_identity_rule_key(investor_name, investor_email, &pans);
    let mut fh = Sha256::new();
    fh.update(raw_pdf_bytes);
    let file_hash = hex::encode(fh.finalize());
    let mis_json = serde_json::to_string(mismatches).unwrap_or_else(|_| "[]".into());
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO cas_identity_rules (rule_key, pan, investor_name, investor_email, policy, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', datetime('now'))
         ON CONFLICT(rule_key) DO UPDATE SET
           pan = CASE WHEN excluded.pan != '' THEN excluded.pan ELSE cas_identity_rules.pan END,
           investor_name = CASE WHEN excluded.investor_name != '' THEN excluded.investor_name ELSE cas_identity_rules.investor_name END,
           investor_email = CASE WHEN excluded.investor_email != '' THEN excluded.investor_email ELSE cas_identity_rules.investor_email END,
           updated_at = datetime('now')",
        params![rule_key, investor_pan.trim().to_uppercase(), investor_name.trim(), investor_email.trim()],
    ).map_err(|e| e.to_string())?;
    let existing_batch: Option<i64> = tx
        .query_row("SELECT id FROM staged_cas_batches WHERE rule_key = ?1 AND file_hash = ?2", params![rule_key, file_hash], |r| r.get(0))
        .optional().map_err(|e| e.to_string())?;
    let batch_id = if let Some(bid) = existing_batch {
        tx.execute("UPDATE staged_cas_batches SET mismatches_json = ?1, updated_at = datetime('now') WHERE id = ?2", params![mis_json, bid]).map_err(|e| e.to_string())?;
        bid
    } else {
        tx.execute(
            "INSERT INTO staged_cas_batches (rule_key, source, file_name, file_hash, investor_name, investor_email, investor_pan, statement_from, statement_to, mismatches_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![rule_key, source, file_name.trim(), file_hash, investor_name.trim(), investor_email.trim(), investor_pan.trim().to_uppercase(), statement_from, statement_to, mis_json],
        ).map_err(|e| e.to_string())?;
        tx.last_insert_rowid()
    };
    let mut occ_map: HashMap<String, usize> = HashMap::new();
    let mut ins = tx.prepare_cached(
        "INSERT OR REPLACE INTO staged_cas_transactions (batch_id, rule_key, tx_fingerprint, payload_json) VALUES (?1, ?2, ?3, ?4)"
    ).map_err(|e| e.to_string())?;
    for item in transactions {
        let raw_amt = if item.units > 0.0 { item.net_amount } else { item.gross_amount };
        let inst = crate::utils::extract_installment_marker(&item.description);
        let base = format!("{}|{}|{}|{}|{:.4}|{:.2}|{}", item.folio_no.trim().to_uppercase(), item.isin.trim().to_uppercase(), item.tx_date.trim(), item.tx_type.trim().to_uppercase(), item.units, raw_amt, inst);
        let occ = occ_map.entry(base).or_insert(0);
        let fp = compute_cas_tx_fingerprint(item, *occ);
        *occ += 1;
        let payload = serde_json::to_string(item).map_err(|e| e.to_string())?;
        ins.execute(params![batch_id, rule_key, fp, payload]).map_err(|e| e.to_string())?;
    }
    drop(ins);
    tx.commit().map_err(|e| e.to_string())?;
    list_staged_groups_impl(conn)?.into_iter().find(|g| g.rule_key == rule_key).ok_or_else(|| "Staged group missing".into())
}
pub fn list_staged_groups_impl(conn: &Connection) -> Result<Vec<StagedCasGroupDto>, String> {
    let mut st = conn.prepare(
        "SELECT b.rule_key, MAX(b.source), MAX(b.investor_name), MAX(b.investor_email), MAX(b.investor_pan),
                MIN(NULLIF(b.statement_from, '')), MAX(NULLIF(b.statement_to, '')), COUNT(DISTINCT b.id),
                (SELECT COUNT(*) FROM staged_cas_transactions t WHERE t.rule_key = b.rule_key),
                (SELECT mismatches_json FROM staged_cas_batches b2 WHERE b2.rule_key = b.rule_key ORDER BY b2.id DESC LIMIT 1),
                MAX(b.updated_at)
         FROM staged_cas_batches b GROUP BY b.rule_key ORDER BY MAX(b.updated_at) DESC"
    ).map_err(|e| e.to_string())?;
    let mut f_st = conn.prepare("SELECT file_name FROM staged_cas_batches WHERE rule_key = ?1 ORDER BY id ASC").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, i64>(7)?, r.get::<_, i64>(8)?, r.get::<_, String>(9)?, r.get::<_, String>(10)?))
    }).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        let file_names: Vec<String> = f_st.query_map(params![row.0], |f| f.get::<_, String>(0)).map_err(|e| e.to_string())?.flatten().collect();
        let mismatches: Vec<CasIdentityMismatch> = serde_json::from_str(&row.9).unwrap_or_default();
        out.push(StagedCasGroupDto {
            rule_key: row.0, source: row.1, investor_name: row.2, investor_email: row.3, investor_pan: row.4,
            statement_from: row.5.unwrap_or_default(), statement_to: row.6.unwrap_or_default(),
            batch_count: row.7.max(0) as usize, staged_tx_count: row.8.max(0) as usize,
            file_names, mismatches, updated_at: crate::utils::utc_db_to_iso(&row.10),
        });
    }
    Ok(out)
}

pub fn resolve_staged_group_impl(
    ledger: &dyn PortfolioLedgerProvider, conn: &mut Connection,
    rule_key: &str, action: &str, remember_policy: Option<&str>, hitl_level: &str,
) -> Result<Option<CasImportBatchStats>, String> {
    let rk = rule_key.trim();
    if let Some(pol) = remember_policy.map(str::trim).filter(|s| matches!(*s, "allow" | "reject" | "pending")) {
        let _ = conn.execute("UPDATE cas_identity_rules SET policy = ?1, updated_at = datetime('now') WHERE rule_key = ?2", params![pol, rk]);
    }
    if action.trim().eq_ignore_ascii_case("discard") {
        conn.execute("DELETE FROM staged_cas_batches WHERE rule_key = ?1", params![rk]).map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let meta: Option<(String, String, String, String, String)> = conn.query_row(
        "SELECT MAX(file_name), MAX(investor_name), MAX(investor_email), MIN(NULLIF(statement_from,'')), MAX(NULLIF(statement_to,'')) FROM staged_cas_batches WHERE rule_key = ?1",
        params![rk],

        |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<String>>(3)?.unwrap_or_default(), r.get::<_, Option<String>>(4)?.unwrap_or_default())),
    ).optional().map_err(|e| e.to_string())?;
    let Some((fname, inv_name, inv_email, s_from, s_to)) = meta else {
        return Err("No staged CAS batches found for this identity".into());
    };
    let txs: Vec<CasLedgerTx> = {
        let mut st = conn.prepare("SELECT payload_json FROM staged_cas_transactions WHERE rule_key = ?1 ORDER BY id ASC").map_err(|e| e.to_string())?;
        let mapped = st.query_map(params![rk], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        mapped.flatten().filter_map(|j| serde_json::from_str::<CasLedgerTx>(&j).ok()).collect()
    };
    if txs.is_empty() { return Err("Staged transaction list is empty".into()); }
    let stats = ledger.import_cas_batch(conn, &fname, &inv_name, &inv_email, &s_from, &s_to, rk.as_bytes(), &txs, hitl_level)?;
    conn.execute("DELETE FROM staged_cas_batches WHERE rule_key = ?1", params![rk]).map_err(|e| e.to_string())?;
    Ok(Some(stats))
}

pub fn list_rules_impl(conn: &Connection) -> Result<Vec<CasIdentityRuleDto>, String> {
    let mut st = conn.prepare("SELECT rule_key, pan, investor_name, investor_email, policy, updated_at FROM cas_identity_rules ORDER BY updated_at DESC").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| {
        let ua: String = r.get(5)?;
        Ok(CasIdentityRuleDto { rule_key: r.get(0)?, pan: r.get(1)?, investor_name: r.get(2)?, investor_email: r.get(3)?, policy: r.get(4)?, updated_at: crate::utils::utc_db_to_iso(&ua) })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
