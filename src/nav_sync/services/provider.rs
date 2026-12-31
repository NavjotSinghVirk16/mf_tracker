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
        let (mut by_code, mut by_isin) = (HashMap::new(), HashMap::new());
        let mut nav_st = conn
            .prepare_cached(
                "SELECT nav FROM nav_history WHERE scheme_code = ?1 ORDER BY nav_date DESC LIMIT 2",
            )
            .map_err(|e| e.to_string())?;
        let mut isin_st = conn
            .prepare_cached(crate::nav_sync::repository::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL)
            .map_err(|e| e.to_string())?;

        let mut load = |code: i64| -> Option<NavSnapshotInfo> {
            if let Some(s) = by_code.get(&code) {
                return Some(*s);
            }
            let mut rows = nav_st.query([code]).ok()?;
            let latest: f64 = rows.next().ok()??.get(0).ok()?;
            let prev: f64 = rows
                .next()
                .ok()?
                .map(|r| r.get(0).unwrap_or(latest))
                .unwrap_or(latest);
            let snap = NavSnapshotInfo {
                latest_nav: latest,
                prev_nav: prev,
            };
            by_code.insert(code, snap);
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
        let mut fallback_st = conn.prepare_cached(
            "SELECT s.scheme_code, (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code) AS max_d
             FROM schemes s LEFT JOIN scheme_isin_links l ON l.isin = ?1 AND l.scheme_code = s.scheme_code
             WHERE (s.isin_growth = ?1 OR s.isin_reinv = ?1) AND COALESCE(l.status, 'unlinked') != 'ignored'
             ORDER BY CASE WHEN s.isin_growth = ?1 THEN 0 ELSE 1 END ASC,
                      CASE s.status WHEN 'active' THEN 0 WHEN 'reactivated' THEN 1 ELSE 2 END ASC,
                      max_d DESC, s.scheme_code DESC LIMIT 1"
        ).map_err(|e| e.to_string())?;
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
}
