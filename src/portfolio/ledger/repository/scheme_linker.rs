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
            resolved.push((isin, info.scheme_code, info.category));
        }
    }
    if resolved.is_empty() { return Ok(0); }

    let tx = portfolio_conn.transaction().map_err(|e| e.to_string())?;
    let mut updated = 0usize;
    {
        let mut upd = tx.prepare_cached("UPDATE transactions SET scheme_code = ?1, category = CASE WHEN (category = '' OR category = 'Other') AND ?2 != '' AND ?2 != 'Other' THEN ?2 ELSE category END WHERE scheme_code IS NULL AND UPPER(TRIM(isin)) = ?3").map_err(|e| e.to_string())?;
        for (isin, code, cat) in resolved {
            updated += upd.execute(params![code, cat, isin]).map_err(|e| e.to_string())?;
        }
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
