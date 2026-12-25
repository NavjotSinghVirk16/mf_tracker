use super::fifo::PortfolioTxRow;
use chrono::NaiveDate;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy)]
pub struct NavSnapshot {
    pub latest_nav: f64,
    pub prev_nav: f64,
}

pub fn fetch_nav_snapshots(nav_conn: &Connection, txs: &[PortfolioTxRow]) -> Result<(HashMap<i64, NavSnapshot>, HashMap<String, NavSnapshot>), String> {
    let (mut by_code, mut by_isin) = (HashMap::new(), HashMap::new());
    let mut nav_stmt = nav_conn.prepare_cached("SELECT nav FROM nav_history WHERE scheme_code = ?1 ORDER BY nav_date DESC LIMIT 2").map_err(|e| e.to_string())?;
    let mut isin_stmt = nav_conn.prepare_cached("SELECT scheme_code FROM schemes WHERE isin_growth = ?1 OR isin_reinv = ?1 LIMIT 1").map_err(|e| e.to_string())?;

    let mut load_code = |code: i64| -> Option<NavSnapshot> {
        if let Some(c) = by_code.get(&code) { return Some(*c); }
        let mut rows = nav_stmt.query([code]).ok()?;
        let latest: f64 = rows.next().ok()??.get(0).ok()?;
        let prev: f64 = rows.next().ok()?.map(|r| r.get(0).unwrap_or(latest)).unwrap_or(latest);
        let snap = NavSnapshot { latest_nav: latest, prev_nav: prev };
        by_code.insert(code, snap);
        Some(snap)
    };

    for tx in txs {
        if let Some(code) = tx.scheme_code { load_code(code); }
        let isin = tx.isin.trim().to_uppercase();
        if !isin.is_empty() && !by_isin.contains_key(&isin) {
            if let Some(code) = tx.scheme_code.or_else(|| isin_stmt.query_row([&isin], |r| r.get::<_, i64>(0)).ok()) {
                if let Some(snap) = load_code(code) { by_isin.insert(isin, snap); }
            }
        }
    }
    Ok((by_code, by_isin))
}
pub fn fetch_full_nav_histories(nav_conn: &Connection, txs: &[PortfolioTxRow]) -> Result<HashMap<String, BTreeMap<NaiveDate, f64>>, String> {
    let mut isin_to_code: HashMap<String, i64> = HashMap::new();
    let mut isin_stmt = nav_conn.prepare_cached("SELECT scheme_code FROM schemes WHERE isin_growth = ?1 OR isin_reinv = ?1 LIMIT 1").map_err(|e| e.to_string())?;

    for tx in txs {
        let isin = tx.isin.trim().to_uppercase();
        if isin.is_empty() || isin_to_code.contains_key(&isin) { continue; }
        if let Some(code) = tx.scheme_code.or_else(|| isin_stmt.query_row([&isin], |r| r.get::<_, i64>(0)).ok()) {
            isin_to_code.insert(isin, code);
        }
    }

    let mut hist_stmt = nav_conn.prepare_cached("SELECT nav_date, nav FROM nav_history WHERE scheme_code = ?1 ORDER BY nav_date ASC").map_err(|e| e.to_string())?;
    let mut result = HashMap::new();
    for (isin, code) in isin_to_code {
        let mut map = BTreeMap::new();
        let rows = hist_stmt.query_map([code], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))).map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            if let Ok(d) = NaiveDate::parse_from_str(&row.0, "%Y-%m-%d") && row.1 > 0.0 {
                map.insert(d, row.1);
            }
        }
        result.insert(isin, map);
    }
    Ok(result)
}
