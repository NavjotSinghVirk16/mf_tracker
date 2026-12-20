use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, Result, params};

/// Tuple representing a parsed scheme row ready for upsert:
/// `(scheme_code, isin_growth, isin_reinv, scheme_name, plan, option, amc_name, category, raw_category, raw_json)`
pub type SchemeRecord = (
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
);

/// Tuple representing a parsed daily NAV data point ready for upsert:
/// `(scheme_code, iso_date, nav_value, raw_json)`
pub type NavRecord = (i64, String, f64, Option<f64>, Option<f64>);

/// Domain model returned by scheme search queries.
#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub scheme_code: i64,
    pub isin_growth: String,
    pub isin_reinv: String,
    pub scheme_name: String,
    pub plan: String,
    pub option: String,
    pub amc_name: String,
    pub category: String,
    pub raw_category: String,
    pub raw_json: String,
}

/// Domain model returned by NAV history queries.
#[derive(Debug, Clone, PartialEq)]
pub struct NavPoint {
    pub nav_date: String,
    pub nav: f64,
    pub repurchase_price: Option<f64>,
    pub sale_price: Option<f64>,
}

/// Opens (or creates) the SQLite database at `db_path`, applies WAL & concurrency PRAGMAs,
/// and runs `migrations/001_schema.sql` embedded at compile time.
pub fn init_db<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let conn = Connection::open(db_path)?;

    // Configure SQLite for concurrent reads alongside background sync writes
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA foreign_keys = ON;
        PRAGMA cache_size = -32000;
        ",
    )?;

    // Execute schema DDL from migrations/001_schema.sql
    conn.execute_batch(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/001_schema.sql"
    )))?;

    Ok(conn)
}

/// Atomically upserts a batch of schemes and their daily NAV rows inside a single transaction.
///
/// Design details:
/// - Deduplicates `schemes` in memory by `scheme_code` before touching SQLite so multi-day
///   historical chunks don't repeatedly re-update the same scheme metadata row.
/// - Preserves existing non-empty `isin_growth`, `isin_reinv`, `plan`, `option`, `amc_name`,
///   and `category` values if a subsequent feed omits them (for example, historical reports
///   do not include separate `Plan` and `Option` columns).
pub fn upsert_nav_batch(
    conn: &mut Connection,
    schemes: &[SchemeRecord],
    navs: &[NavRecord],
) -> Result<()> {
    if schemes.is_empty() && navs.is_empty() {
        return Ok(());
    }

    // Deduplicate scheme metadata in memory (last entry wins within the batch)
    let mut unique_schemes: HashMap<i64, &SchemeRecord> = HashMap::with_capacity(schemes.len());
    for s in schemes {
        unique_schemes.insert(s.0, s);
    }

    let tx = conn.transaction()?;

    {
        let mut upsert_scheme = tx.prepare_cached(
            "
            INSERT INTO schemes (
                scheme_code, isin_growth, isin_reinv, scheme_name, plan, option,
                amc_name, category, raw_category, raw_json, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, datetime('now'))
            ON CONFLICT(scheme_code) DO UPDATE SET
                isin_growth  = CASE WHEN excluded.isin_growth  != '' THEN excluded.isin_growth  ELSE schemes.isin_growth  END,
                isin_reinv   = CASE WHEN excluded.isin_reinv   != '' THEN excluded.isin_reinv   ELSE schemes.isin_reinv   END,
                scheme_name  = CASE WHEN excluded.scheme_name  != '' THEN excluded.scheme_name  ELSE schemes.scheme_name  END,
                plan         = CASE WHEN excluded.plan         != '' THEN excluded.plan         ELSE schemes.plan         END,
                option       = CASE WHEN excluded.option       != '' THEN excluded.option       ELSE schemes.option       END,
                amc_name     = CASE WHEN excluded.amc_name     != '' THEN excluded.amc_name     ELSE schemes.amc_name     END,
                category     = CASE WHEN excluded.category     != 'Other' THEN excluded.category ELSE schemes.category     END,
                raw_category = CASE WHEN excluded.raw_category != '' THEN excluded.raw_category ELSE schemes.raw_category END,
                raw_json     = CASE WHEN excluded.raw_json     != '{}' THEN excluded.raw_json   ELSE schemes.raw_json     END,
                updated_at   = datetime('now')
            ",
        )?;

        for s in unique_schemes.values() {
            upsert_scheme.execute(params![s.0, s.1, s.2, s.3, s.4, s.5, s.6, s.7, s.8, s.9])?;
        }
    }

    {
        let mut upsert_nav = tx.prepare_cached(
            "
            INSERT INTO nav_history (scheme_code, nav_date, nav, repurchase_price, sale_price)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(scheme_code, nav_date) DO UPDATE SET
                nav              = excluded.nav,
                repurchase_price = COALESCE(excluded.repurchase_price, nav_history.repurchase_price),
                sale_price       = COALESCE(excluded.sale_price, nav_history.sale_price)
            ",
        )?;

        for n in navs {
            upsert_nav.execute(params![n.0, n.1, n.2, n.3, n.4])?;
        }
    }

    tx.commit()?;
    Ok(())
}

/// Fetches chronological NAV history for a single scheme, optionally bounded by `from_date`
/// and `to_date` (`YYYY-MM-DD`).
pub fn get_scheme_nav_history(
    conn: &Connection,
    scheme_code: i64,
    from_date: Option<&str>,
    to_date: Option<&str>,
) -> Result<Vec<NavPoint>> {
    let mut stmt = conn.prepare_cached(
        "
        SELECT nav_date, nav, repurchase_price, sale_price
        FROM nav_history
        WHERE scheme_code = ?1
          AND (?2 IS NULL OR nav_date >= ?2)
          AND (?3 IS NULL OR nav_date <= ?3)
        ORDER BY nav_date ASC
        ",
    )?;

    let rows = stmt.query_map(params![scheme_code, from_date, to_date], |row| {
        Ok(NavPoint {
            nav_date: row.get(0)?,
            nav: row.get(1)?,
            repurchase_price: row.get(2)?,
            sale_price: row.get(3)?,
        })
    })?;

    rows.collect()
}

/// Searches schemes by exact `scheme_code`, exact ISIN (`isin_growth` or `isin_reinv`),
/// or case-insensitive substring match on `scheme_name` / `amc_name` (up to 50 results).
pub fn search_schemes(conn: &Connection, query: &str) -> Result<Vec<Scheme>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let code_opt: Option<i64> = trimmed.parse().ok();
    let like_pattern = format!("%{}%", trimmed);

    let mut stmt = conn.prepare_cached(
        "
        SELECT
            scheme_code, isin_growth, isin_reinv, scheme_name, plan, option,
            amc_name, category, raw_category, raw_json
        FROM schemes
        WHERE (?1 IS NOT NULL AND scheme_code = ?1)
           OR isin_growth = ?2
           OR isin_reinv  = ?2
           OR scheme_name LIKE ?3 COLLATE NOCASE
           OR amc_name    LIKE ?3 COLLATE NOCASE
        ORDER BY scheme_name ASC
        LIMIT 50
        ",
    )?;

    let rows = stmt.query_map(params![code_opt, trimmed, like_pattern], |row| {
        Ok(Scheme {
            scheme_code: row.get(0)?,
            isin_growth: row.get(1)?,
            isin_reinv: row.get(2)?,
            scheme_name: row.get(3)?,
            plan: row.get(4)?,
            option: row.get(5)?,
            amc_name: row.get(6)?,
            category: row.get(7)?,
            raw_category: row.get(8)?,
            raw_json: row.get(9)?,
        })
    })?;

    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper to spin up a fresh in-memory SQLite DB with `migrations/001_schema.sql` applied.
    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().expect("Failed to open in-memory SQLite DB");
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations/001_schema.sql"
        )))
        .expect("Failed to apply 001_schema.sql");
        conn
    }

    #[test]
    fn test_upsert_preserves_plan_option_and_stores_raw_json() {
        let mut conn = setup_test_db();

        let scheme_raw =
            r#"{"Scheme Code":"122639","Plan":"Direct Plan","Option":"Growth Option"}"#;
        let nav_raw = r#"{"Scheme Code":"122639","Net Asset Value":"96.44","Date":"18-Dec-2026"}"#;

        let schemes = vec![(
            122639,
            "INF879O01027".to_string(),
            "".to_string(),
            "Parag Parikh Flexi Cap Fund".to_string(),
            "Direct Plan".to_string(),
            "Growth Option".to_string(),
            "PPFAS Mutual Fund".to_string(),
            "Equity".to_string(),
            "Open Ended Schemes(Equity Scheme - Flexi Cap Fund)".to_string(),
            scheme_raw.to_string(),
        )];

        let navs = vec![
            (122639, "2026-12-17".to_string(), 96.10, None, None),
            (
                122639,
                "2026-12-18".to_string(),
                96.44,
                Some(95.48),
                Some(96.44),
            ),
        ];

        upsert_nav_batch(&mut conn, &schemes, &navs).expect("Initial upsert failed");

        // Verify search by code, ISIN, and name
        let found = search_schemes(&conn, "122639").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].plan, "Direct Plan");
        assert_eq!(found[0].option, "Growth Option");
        assert_eq!(found[0].raw_json, scheme_raw);

        let found_by_isin = search_schemes(&conn, "INF879O01027").unwrap();
        assert_eq!(found_by_isin.len(), 1);

        // Simulate a historical backfill row that lacks separate `plan` and `option` columns
        let hist_scheme = vec![(
            122639,
            "INF879O01027".to_string(),
            "".to_string(),
            "Parag Parikh Flexi Cap Fund".to_string(),
            "".to_string(), // empty plan in historical feed
            "".to_string(), // empty option in historical feed
            "PPFAS Mutual Fund".to_string(),
            "Equity".to_string(),
            "".to_string(),
            "{}".to_string(),
        )];
        let hist_nav = vec![(122639, "2026-12-16".to_string(), 95.80, Some(94.85), None)];

        upsert_nav_batch(&mut conn, &hist_scheme, &hist_nav).expect("Historical upsert failed");

        // Existing `plan`, `option`, and `raw_json` must remain intact
        let after = search_schemes(&conn, "122639").unwrap();
        assert_eq!(after[0].plan, "Direct Plan");
        assert_eq!(after[0].option, "Growth Option");
        assert_eq!(after[0].raw_json, scheme_raw);

        // Verify date-bounded NAV history query and repurchase/sale prices
        let bounded =
            get_scheme_nav_history(&conn, 122639, Some("2026-12-17"), Some("2026-12-18")).unwrap();
        assert_eq!(bounded.len(), 2);
        assert_eq!(bounded[0].nav_date, "2026-12-17");
        assert_eq!(bounded[1].nav_date, "2026-12-18");
        assert_eq!(bounded[1].repurchase_price, Some(95.48));
        assert_eq!(bounded[1].sale_price, Some(96.44));
    }

    #[test]
    fn test_search_schemes_empty_query_returns_empty() {
        let conn = setup_test_db();
        let results = search_schemes(&conn, "   ").unwrap();
        assert!(results.is_empty());
    }
}
