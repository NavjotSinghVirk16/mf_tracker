use crate::nav_sync::repository::nav_repo::open_readonly_nav_db;
use crate::state::{NavProvider, NavSnapshotInfo, ResolvedSchemeInfo};
use chrono::NaiveDate;
use rusqlite::OptionalExtension;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

pub struct SqliteNavProvider {
    pub nav_db_path: PathBuf,
}

impl NavProvider for SqliteNavProvider {
    fn resolve_scheme_by_isin(&self, isin: &str) -> Result<Option<ResolvedSchemeInfo>, String> {
        let clean = isin.trim().to_uppercase();
        if clean.is_empty() {
            return Ok(None);
        }
        let conn = open_readonly_nav_db(&self.nav_db_path).map_err(|e| e.to_string())?;
        conn.query_row(
            crate::nav_sync::repository::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL,
            [&clean],
            |r| {
                let raw_id: i64 = r.get(1)?;
                let amc_name: String = r.get(2)?;
                let amc_id = if raw_id != 0 {
                    raw_id
                } else {
                    crate::utils::compute_amc_id(&amc_name)
                };
                Ok(ResolvedSchemeInfo {
                    scheme_code: r.get(0)?,
                    amc_id,
                    amc_name,
                    category: r.get(3)?,
                    canonical_name: r.get(4)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    fn get_nav_snapshots(
        &self,
        codes: &[i64],
        isins: &[String],
    ) -> Result<
        (
            HashMap<i64, NavSnapshotInfo>,
            HashMap<String, NavSnapshotInfo>,
        ),
        String,
    > {
        let conn = open_readonly_nav_db(&self.nav_db_path).map_err(|e| e.to_string())?;
        let mut by_code: HashMap<i64, NavSnapshotInfo> = HashMap::new();
        let mut by_isin: HashMap<String, NavSnapshotInfo> = HashMap::new();
        let mut nav_st = conn

            .prepare_cached(
                "SELECT nav, nav_date FROM nav_history WHERE scheme_code = ?1 ORDER BY nav_date DESC LIMIT 2",
            )
            .map_err(|e| e.to_string())?;
        let mut isin_st = conn
            .prepare_cached(crate::nav_sync::repository::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL)
            .map_err(|e| e.to_string())?;

        let mut load = |code: i64| -> Option<NavSnapshotInfo> {
            if let Some(s) = by_code.get(&code) {
                return Some(s.clone());
            }
            let mut rows = nav_st.query([code]).ok()?;
            let first = rows.next().ok()??;
            let latest: f64 = first.get(0).ok()?;
            let latest_nav_date: Option<String> = first.get(1).ok();
            let prev: f64 = rows
                .next()
                .ok()?
                .map(|r| r.get(0).unwrap_or(latest))
                .unwrap_or(latest);
            let snap = NavSnapshotInfo {
                latest_nav: latest,
                prev_nav: prev,
                latest_nav_date,
            };
            by_code.insert(code, snap.clone());
            Some(snap)
        };
        for &c in codes {
            load(c);
        }
        for raw in isins {
            let clean = raw.trim().to_uppercase();
            if !clean.is_empty()
                && !by_isin.contains_key(&clean)
                && let Some(c) = isin_st.query_row([&clean], |r| r.get::<_, i64>(0)).ok()
                && let Some(snap) = load(c)
            {
                by_isin.insert(clean, snap);
            }
        }
        Ok((by_code, by_isin))
    }

    fn get_full_nav_histories(
        &self,
        items: &[(String, Option<i64>)],
    ) -> Result<HashMap<String, BTreeMap<NaiveDate, f64>>, String> {
        let conn = open_readonly_nav_db(&self.nav_db_path).map_err(|e| e.to_string())?;
        let mut linked_st = conn.prepare_cached("SELECT scheme_code FROM scheme_isin_links WHERE isin = ?1 AND status = 'confirmed' ORDER BY priority DESC, scheme_code ASC").map_err(|e| e.to_string())?;
        let mut fallback_st = conn.prepare_cached(crate::nav_sync::repository::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL).map_err(|e| e.to_string())?;
        let mut isin_codes: HashMap<String, Vec<i64>> = HashMap::new();
        for (raw, code_opt) in items {
            let clean = raw.trim().to_uppercase();
            if clean.is_empty() || isin_codes.contains_key(&clean) {
                continue;
            }
            let mut codes: Vec<i64> = linked_st
                .query_map([&clean], |r| r.get::<_, i64>(0))
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .collect();
            if codes.is_empty()
                && let Some(c) = (*code_opt)
                    .or_else(|| fallback_st.query_row([&clean], |r| r.get::<_, i64>(0)).ok())
            {
                codes.push(c);
            }
            if !codes.is_empty() {
                isin_codes.insert(clean, codes);
            }
        }
        let mut hist_st = conn.prepare_cached("SELECT nav_date, nav FROM nav_history WHERE scheme_code = ?1 ORDER BY nav_date ASC").map_err(|e| e.to_string())?;
        let mut out = HashMap::new();
        for (isin, codes) in isin_codes {
            let mut map = BTreeMap::new();
            for code in codes {
                for row in hist_st
                    .query_map([code], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
                    })
                    .map_err(|e| e.to_string())?
                    .flatten()
                {
                    if let Ok(d) = NaiveDate::parse_from_str(&row.0, "%Y-%m-%d")
                        && row.1 > 0.0
                    {
                        map.insert(d, row.1);
                    }
                }
            }
            out.insert(isin, map);
        }
        Ok(out)
    }

    fn compute_missing_nav_ranges(
        &self,
        reqs: &[(String, Option<i64>, String)],
        today: NaiveDate,
    ) -> Result<Vec<(NaiveDate, NaiveDate)>, String> {
        let conn = open_readonly_nav_db(&self.nav_db_path).map_err(|e| e.to_string())?;
        let mut isin_st = conn.prepare_cached(crate::nav_sync::repository::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL).map_err(|e| e.to_string())?;
        let mut bounds_st = conn.prepare_cached("SELECT MIN(nav_date), MAX(nav_date) FROM nav_history WHERE scheme_code = ?1").map_err(|e| e.to_string())?;
        let mut ranges = Vec::new();
        for (raw_isin, code_opt, earliest_str) in reqs {
            let Ok(tx_d) = NaiveDate::parse_from_str(earliest_str.trim(), "%Y-%m-%d") else { continue };
            let clean_isin = raw_isin.trim().to_uppercase();
            let code = (*code_opt).or_else(|| if clean_isin.is_empty() { None } else { isin_st.query_row([&clean_isin], |r| r.get::<_, i64>(0)).ok() });
            let Some(sc) = code else { continue };
            let (min_s, max_s): (Option<String>, Option<String>) = bounds_st.query_row([sc], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or((None, None));
            match (min_s.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()), max_s.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())) {
                (Some(min_d), Some(max_d)) => {
                    if tx_d < min_d { ranges.push((tx_d, min_d - chrono::Duration::days(1))); }
                    if max_d < today - chrono::Duration::days(5) { ranges.push((max_d + chrono::Duration::days(1), today)); }
                }
                _ => { if tx_d <= today { ranges.push((tx_d, today)); } }
            }
        }
        Ok(crate::nav_sync::repository::nav_repo::coalesce_date_ranges(ranges))
    }
}
