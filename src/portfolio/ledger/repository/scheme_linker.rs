use rusqlite::{Connection, OptionalExtension, params};
use tracing::info;

pub fn backfill_missing_scheme_codes(portfolio_conn: &mut Connection, nav_conn: &Connection) -> Result<usize, String> {
    let unmapped: Vec<String> = {
        let mut st = portfolio_conn
            .prepare("SELECT DISTINCT UPPER(TRIM(isin)) FROM transactions WHERE scheme_code IS NULL AND TRIM(isin) != ''")
            .map_err(|e| format!("Failed querying unmapped ISINs: {e}"))?;
        let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        rows
    };
    if unmapped.is_empty() { return Ok(0); }

    let mut lookup = nav_conn
        .prepare_cached("SELECT scheme_code, category FROM schemes WHERE isin_growth = ?1 OR isin_reinv = ?1 ORDER BY CASE status WHEN 'active' THEN 0 WHEN 'reactivated' THEN 1 ELSE 2 END ASC, updated_at DESC LIMIT 1")
        .map_err(|e| format!("Failed preparing AMFI ISIN lookup: {e}"))?;

    let mut resolved = Vec::new();
    for isin in unmapped {
        if let Some((code, cat)) = lookup.query_row([&isin], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).optional().map_err(|e| e.to_string())? {
            resolved.push((isin, code, cat));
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
