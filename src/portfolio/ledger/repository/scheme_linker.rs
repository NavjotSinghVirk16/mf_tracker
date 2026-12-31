use crate::state::NavProvider;
use rusqlite::{Connection, params};
use tracing::info;

pub fn backfill_missing_scheme_codes(portfolio_conn: &mut Connection, nav_provider: &dyn NavProvider) -> Result<usize, String> {
    let unmapped: Vec<String> = {
        let mut st = portfolio_conn
            .prepare("SELECT DISTINCT UPPER(TRIM(isin)) FROM transactions WHERE scheme_code IS NULL AND TRIM(isin) != ''")
            .map_err(|e| format!("Failed querying unmapped ISINs: {e}"))?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        rows
    };
    if unmapped.is_empty() { return Ok(0); }

    let mut resolved = Vec::new();
    for isin in unmapped {
        if let Some(info) = nav_provider.resolve_scheme_by_isin(&isin)? {
            resolved.push((isin, info.scheme_code, info.amc_id, info.amc_name, info.category));
        }
    }
    if resolved.is_empty() { return Ok(0); }

    let tx = portfolio_conn.transaction().map_err(|e| e.to_string())?;
    let mut updated = 0usize;
    {
        let mut upd = tx.prepare_cached("UPDATE transactions SET scheme_code = ?1, amc_id = CASE WHEN ?2 != 0 THEN ?2 ELSE amc_id END, category = CASE WHEN (category = '' OR category = 'Other') AND ?3 != '' AND ?3 != 'Other' THEN ?3 ELSE category END WHERE scheme_code IS NULL AND UPPER(TRIM(isin)) = ?4").map_err(|e| e.to_string())?;
        for (isin, code, aid, aname, cat) in resolved {
            updated += upd.execute(params![code, aid, cat, isin]).map_err(|e| e.to_string())?;
            if aid != 0 {
                let mut f_st = tx.prepare_cached("SELECT DISTINCT f.id, f.folio_no, f.registrar, f.investor_name, f.pan, f.kyc_status FROM folios f JOIN transactions t ON t.folio_id = f.id WHERE UPPER(TRIM(t.isin)) = ?1 AND f.amc_id != ?2").map_err(|e| e.to_string())?;
                let old_folios: Vec<(i64, String, String, String, String, String)> = f_st.query_map(params![isin, aid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
                for (old_fid, fno, reg, inv, pan, kyc) in old_folios {
                    tx.execute("INSERT INTO folios (folio_no, amc_id, amc_name, registrar, investor_name, pan, kyc_status, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,datetime('now')) ON CONFLICT(folio_no, amc_id) DO UPDATE SET registrar=CASE WHEN excluded.registrar!='' THEN excluded.registrar ELSE folios.registrar END, investor_name=CASE WHEN excluded.investor_name!='' THEN excluded.investor_name ELSE folios.investor_name END, pan=CASE WHEN excluded.pan!='' THEN excluded.pan ELSE folios.pan END, kyc_status=CASE WHEN excluded.kyc_status!='' THEN excluded.kyc_status ELSE folios.kyc_status END", params![fno, aid, aname, reg, inv, pan, kyc]).map_err(|e| e.to_string())?;
                    let new_fid: i64 = tx.query_row("SELECT id FROM folios WHERE folio_no = ?1 AND amc_id = ?2", params![fno, aid], |r| r.get(0)).map_err(|e| e.to_string())?;
                    tx.execute("UPDATE transactions SET folio_id = ?1, amc_id = ?2 WHERE folio_id = ?3 AND UPPER(TRIM(isin)) = ?4", params![new_fid, aid, old_fid, isin]).map_err(|e| e.to_string())?;
                }
            }
        }
        let _ = tx.execute("DELETE FROM folios WHERE id NOT IN (SELECT DISTINCT folio_id FROM transactions)", []);
    }
    tx.commit().map_err(|e| e.to_string())?;
    if updated > 0 { info!(updated, "Backfilled missing scheme_codes and categories from AMFI DB"); }
    Ok(updated)
}

pub struct DirectPortfolioMaintProvider;

impl crate::state::PortfolioMaintenanceProvider for DirectPortfolioMaintProvider {
    fn relink_schemes(&self, state: &crate::state::AppState, port_db: &std::sync::Arc<std::sync::Mutex<Connection>>) -> Result<usize, String> {
        let nav = state.nav()?;
        let mut pc = port_db.lock().map_err(|_| "Portfolio DB lock poisoned".to_string())?;
        backfill_missing_scheme_codes(&mut pc, nav)
    }
}
