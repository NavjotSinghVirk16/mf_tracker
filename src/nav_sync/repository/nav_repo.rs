use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use std::collections::HashMap;
use tracing::{debug, info, trace};
#[cfg(test)]
use tracing::warn;
#[cfg(test)]
use serde::Serialize;
pub use super::schema::*;
pub use super::sync_audit::*;
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scheme {
    pub scheme_code: i64, pub isin_growth: String, pub isin_reinv: String, pub scheme_name: String,
    pub plan: String, pub option: String, pub amc_name: String, pub category: String,
    pub raw_category: String, pub raw_json: String, pub status: String,
}
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NavPoint { pub nav_date: String, pub nav: f64, pub repurchase_price: Option<f64>, pub sale_price: Option<f64> }
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CarryForwardNav { pub scheme_code: i64, pub requested_date: String, pub resolved_nav_date: String, pub nav: f64, pub days_stale: i64, pub is_stale: bool }

pub fn upsert_nav_batch(
    conn: &mut Connection,
    schemes: &[SchemeRecord],
    navs: &[NavRecord],
) -> Result<UpsertCounts> {
    if schemes.is_empty() && navs.is_empty() {
        return Ok(UpsertCounts::default());
    }

    let mut unique_schemes: HashMap<i64, &SchemeRecord> = HashMap::with_capacity(schemes.len());
    for s in schemes {
        unique_schemes.insert(s.0, s);
    }
    trace!(
        raw_schemes = schemes.len(),
        unique_schemes = unique_schemes.len(),
        nav_candidates = navs.len(),
        "Starting IMMEDIATE transaction for NAV batch upsert"
    );

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    {
        let mut upsert_scheme = tx.prepare_cached(
            "
            INSERT INTO schemes (
                scheme_code, isin_growth, isin_reinv, scheme_name, plan, option,
                amc_id, amc_name, category, raw_category, raw_json, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, datetime('now'))
            ON CONFLICT(scheme_code) DO UPDATE SET
                isin_growth  = CASE WHEN excluded.isin_growth  != '' THEN excluded.isin_growth  ELSE schemes.isin_growth  END,
                isin_reinv   = CASE WHEN excluded.isin_reinv   != '' THEN excluded.isin_reinv   ELSE schemes.isin_reinv   END,
                scheme_name  = CASE WHEN excluded.scheme_name  != '' THEN excluded.scheme_name  ELSE schemes.scheme_name  END,
                plan         = CASE WHEN excluded.plan         != '' THEN excluded.plan         ELSE schemes.plan         END,
                option       = CASE WHEN excluded.option       != '' THEN excluded.option       ELSE schemes.option       END,
                amc_id       = CASE WHEN excluded.amc_id       != 0  THEN excluded.amc_id       ELSE schemes.amc_id       END,
                amc_name     = CASE WHEN excluded.amc_name     != '' THEN excluded.amc_name     ELSE schemes.amc_name     END,
                category     = CASE WHEN excluded.category     != 'Other' THEN excluded.category ELSE schemes.category     END,
                raw_category = CASE WHEN excluded.raw_category != '' THEN excluded.raw_category ELSE schemes.raw_category END,
                raw_json     = CASE WHEN excluded.raw_json     != '{}' THEN excluded.raw_json   ELSE schemes.raw_json     END,
                updated_at   = datetime('now')
            ",
        )?;

        for s in unique_schemes.values() {
            let amc_id = crate::utils::compute_amc_id(&s.6);
            upsert_scheme.execute(params![s.0, s.1, s.2, s.3, s.4, s.5, amc_id, s.6, s.7, s.8, s.9])?;
        }
    }

    let mut counts = UpsertCounts::default();

    {
        let mut check_existing = tx.prepare_cached(
            "SELECT nav FROM nav_history WHERE scheme_code = ?1 AND nav_date = ?2",
        )?;

        let mut upsert_nav = tx.prepare_cached(
            "
            INSERT INTO nav_history (scheme_code, nav_date, nav, repurchase_price, sale_price)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(scheme_code, nav_date) DO UPDATE SET
                nav              = excluded.nav,
                repurchase_price = COALESCE(excluded.repurchase_price, nav_history.repurchase_price),
                sale_price       = COALESCE(excluded.sale_price, nav_history.sale_price)
            WHERE ABS(nav_history.nav - excluded.nav) > 1e-6
               OR (excluded.repurchase_price IS NOT NULL AND nav_history.repurchase_price IS NOT excluded.repurchase_price)
               OR (excluded.sale_price IS NOT NULL AND nav_history.sale_price IS NOT excluded.sale_price)
            ",
        )?;

        for n in navs {
            if !n.2.is_finite() || n.2 <= 0.0 {
                continue;
            }

            let existing_nav: Option<f64> = check_existing
                .query_row(params![n.0, n.1], |r| r.get(0))
                .optional()?;

            let changed = upsert_nav.execute(params![n.0, n.1, n.2, n.3, n.4])?;
            if changed > 0 {
                if existing_nav.is_some() {
                    counts.updated += 1;
                } else {
                    counts.inserted += 1;
                }
            }
        }
    }

    tx.commit()?;
    let mut touched_isins = std::collections::BTreeSet::new();
    for s in unique_schemes.values() {
        if !s.1.trim().is_empty() { touched_isins.insert(s.1.trim().to_uppercase()); }
        if !s.2.trim().is_empty() { touched_isins.insert(s.2.trim().to_uppercase()); }
    }
    let _ = super::isin_links::evaluate_isin_links_for_set(conn, &touched_isins)?;
    debug!(
        unique_schemes = unique_schemes.len(),
        nav_candidates = navs.len(),
        inserted = counts.inserted,
        updated = counts.updated,
        unchanged = navs.len().saturating_sub(counts.inserted + counts.updated),
        "Committed AMFI NAV batch upsert"
    );
    Ok(counts)
}

/// Finds the oldest `MAX(nav_date)` across all non-closed schemes (`status IN ('active', 'reactivated')`).
///
/// Returns `Ok(None)` when no active/reactivated schemes have any NAV history yet.
pub fn coalesce_date_ranges(mut ranges: Vec<(NaiveDate, NaiveDate)>) -> Vec<(NaiveDate, NaiveDate)> {
    ranges.retain(|(s, e)| s <= e);
    if ranges.is_empty() { return Vec::new(); }
    ranges.sort_by_key(|r| r.0);
    let mut merged = vec![ranges[0]];
    for (s, e) in ranges.into_iter().skip(1) {
        let last = merged.last_mut().unwrap();
        if s <= last.1 + chrono::Duration::days(1) {
            if e > last.1 { last.1 = e; }
        } else {
            merged.push((s, e));
        }
    }
    merged
}

pub fn get_latest_db_nav_date(conn: &Connection) -> Result<Option<NaiveDate>> {
    let d: Option<String> = conn.query_row("SELECT MAX(nav_date) FROM nav_history", [], |r| r.get(0))?;
    Ok(d.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()))
}

pub fn get_closed_schemes_max_dates(conn: &Connection) -> Result<HashMap<i64, NaiveDate>> {
    let mut st = conn.prepare(
        "SELECT s.scheme_code, MAX(n.nav_date) FROM schemes s JOIN nav_history n ON n.scheme_code = s.scheme_code WHERE s.status = 'closed' GROUP BY s.scheme_code",
    )?;
    let mut out = HashMap::new();
    for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.flatten() {
        if let Ok(d) = NaiveDate::parse_from_str(&row.1, "%Y-%m-%d") {
            out.insert(row.0, d);
        }
    }
    Ok(out)
}

pub fn get_reactivated_catchup_ranges(conn: &Connection, prior_closed: &HashMap<i64, NaiveDate>, rolling_start: NaiveDate) -> Result<Vec<(NaiveDate, NaiveDate)>> {
    if prior_closed.is_empty() { return Ok(Vec::new()); }
    let mut st = conn.prepare("SELECT scheme_code FROM schemes WHERE status = 'reactivated'")?;
    let codes: Vec<i64> = st.query_map([], |r| r.get(0))?.filter_map(Result::ok).collect();
    let end_d = rolling_start - chrono::Duration::days(1);
    let mut ranges = Vec::new();
    for code in codes {
        if let Some(&old_max) = prior_closed.get(&code) {
            let start_d = old_max + chrono::Duration::days(1);
            if start_d <= end_d { ranges.push((start_d, end_d)); }
        }
    }
    Ok(coalesce_date_ranges(ranges))
}

pub fn detect_active_nav_holes(conn: &Connection, max_gap_days: i64) -> Result<Vec<(NaiveDate, NaiveDate)>> {
    let mut st = conn.prepare(
        "SELECT n.scheme_code, n.nav_date FROM nav_history n JOIN schemes s ON s.scheme_code = n.scheme_code WHERE s.status IN ('active', 'reactivated') ORDER BY n.scheme_code ASC, n.nav_date ASC",
    )?;
    let mut rows = st.query([])?;
    let (mut prev_code, mut prev_date, mut holes) = (None::<i64>, None::<NaiveDate>, Vec::new());
    while let Some(r) = rows.next()? {
        let code: i64 = r.get(0)?;
        let Ok(d) = NaiveDate::parse_from_str(&r.get::<_, String>(1)?, "%Y-%m-%d") else { continue };
        if prev_code == Some(code)
            && let Some(pd) = prev_date
            && (d - pd).num_days() > max_gap_days
        {
            holes.push((pd + chrono::Duration::days(1), d - chrono::Duration::days(1)));
        }
        prev_code = Some(code);
        prev_date = Some(d);
    }
    Ok(coalesce_date_ranges(holes))
}

pub fn get_oldest_active_scheme_max_date(conn: &Connection) -> Result<Option<NaiveDate>> {
    let min_max_str: Option<String> = conn.query_row(
        "
        SELECT MIN(max_d)
        FROM (
            SELECT MAX(n.nav_date) AS max_d
            FROM schemes s
            JOIN nav_history n ON n.scheme_code = s.scheme_code
            WHERE s.status IN ('active', 'reactivated')
            GROUP BY s.scheme_code
        )
        ",
        [],
        |row| row.get(0),
    )?;

    Ok(min_max_str.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()))
}

/// Updates scheme lifecycle statuses (`active`, `closed`, `reactivated`) using the **100-day rule**:
/// - A scheme is marked `closed` ONLY if it has **zero NAVs in the last 100 days** (`>= reference_date - 100 days`),
///   which covers the full 85-day sweep plus a 15-day safety buffer before it to prevent false closures
///   on partial AMFI responses or interval funds.
/// - A previously `closed` scheme that now has a NAV within the last 100 days transitions to `reactivated`.
/// - All other schemes with a NAV within the last 100 days remain `active`.
pub fn refresh_scheme_lifecycle_statuses(
    conn: &mut Connection,
    reference_date: NaiveDate,
) -> Result<LifecycleTransitionStats> {
    let cfg = crate::nav_sync::config::NavSyncConfig::load();
    let closed_days = cfg.lifecycle_closed_days.max(1);
    let cutoff_str = (reference_date - chrono::Duration::days(closed_days))
        .format("%Y-%m-%d")
        .to_string();
    let ref_str = reference_date.format("%Y-%m-%d").to_string();

    let window_rows: i64 = conn.query_row(
        "SELECT COUNT(*) FROM nav_history WHERE nav_date >= ?1 AND nav_date <= ?2",
        params![cutoff_str, ref_str],

        |r| r.get(0),
    )?;
    if (window_rows.max(0) as usize) < cfg.min_rows_for_lifecycle_update {
        let msg = format!(
            "Skipping 100-day lifecycle refresh: only {window_rows} NAV rows exist between {cutoff_str} and {ref_str} (minimum required: {})",
            cfg.min_rows_for_lifecycle_update
        );
        return Err(rusqlite::Error::ToSqlConversionFailure(msg.into()));
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    // 1. Reactivate previously closed schemes that now have a NAV within the last 100 days
    let reactivated_count = tx.execute(
        "
        UPDATE schemes
        SET status = 'reactivated',
            status_updated_at = datetime('now')
        WHERE status = 'closed'
          AND EXISTS (
              SELECT 1
              FROM nav_history n
              WHERE n.scheme_code = schemes.scheme_code
                AND n.nav_date >= ?1
          )
        ",
        params![cutoff_str],
    )?;

    // 2. Ensure schemes with NAVs in the last 100 days are marked active (unless already active/reactivated)
    tx.execute(
        "
        UPDATE schemes
        SET status = 'active'
        WHERE status NOT IN ('active', 'reactivated')
          AND EXISTS (
              SELECT 1
              FROM nav_history n
              WHERE n.scheme_code = schemes.scheme_code
                AND n.nav_date >= ?1
          )
        ",
        params![cutoff_str],
    )?;

    // 3. Mark schemes with NO NAV in the last 100 days (missing in 85d sweep + 15d prior buffer) as closed
    let closed_count = tx.execute(
        "
        UPDATE schemes
        SET status = 'closed',
            status_updated_at = datetime('now')
        WHERE status != 'closed'
          AND NOT EXISTS (
              SELECT 1
              FROM nav_history n
              WHERE n.scheme_code = schemes.scheme_code
                AND n.nav_date >= ?1
          )
        ",
        params![cutoff_str],
    )?;

    tx.commit()?;
    info!(
        %reference_date,
        %cutoff_str,
        reactivated_count,
        closed_count,
        "Refreshed 100-day scheme lifecycle statuses"
    );

    Ok(LifecycleTransitionStats {
        reactivated_count,
        closed_count,
    })
}

/// Carry-forward NAV lookup: resolves `target_date` (`YYYY-MM-DD`) to the most recent
/// available NAV on or before `target_date` so weekend/holiday portfolio valuations never fail.
/// Flags `is_stale = true` if the resolved NAV is more than 5 calendar days older than `target_date`.
#[cfg(test)]
pub fn get_nav_on_or_before(
    conn: &Connection,
    scheme_code: i64,
    target_date: &str,
) -> Result<Option<CarryForwardNav>> {
    let row: Option<(String, f64)> = conn
        .query_row(
            "
            SELECT nav_date, nav
            FROM nav_history
            WHERE scheme_code = ?1 AND nav_date <= ?2
            ORDER BY nav_date DESC
            LIMIT 1
            ",
            params![scheme_code, target_date],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;

    let Some((resolved_date, nav)) = row else {
        return Ok(None);
    };

    let days_stale = match (
        NaiveDate::parse_from_str(target_date.trim(), "%Y-%m-%d"),
        NaiveDate::parse_from_str(&resolved_date, "%Y-%m-%d"),
    ) {
        (Ok(req_d), Ok(res_d)) => (req_d - res_d).num_days().max(0),
        _ => 0,
    };

    let stale_days = crate::nav_sync::config::NavSyncConfig::load().stale_days_threshold.max(1);
    let is_stale = days_stale > stale_days;
    if is_stale {
        warn!(
            scheme_code,
            requested_date = %target_date,
            resolved_nav_date = %resolved_date,
            days_stale,
            "Carry-forward NAV lookup resolved to stale data (>5 days)"
        );
    } else {
        trace!(
            scheme_code,
            requested_date = %target_date,
            resolved_nav_date = %resolved_date,
            nav,
            days_stale,
            "Resolved carry-forward NAV"
        );
    }

    Ok(Some(CarryForwardNav {
        scheme_code,
        requested_date: target_date.to_string(),
        resolved_nav_date: resolved_date,
        nav,
        days_stale,
        is_stale,
    }))
}

/// Fetches chronological NAV history for a single scheme, optionally bounded by `from_date`
/// and `to_date` (`YYYY-MM-DD`).
#[cfg(test)]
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
#[cfg(test)]
pub fn search_schemes(conn: &Connection, query: &str) -> Result<Vec<Scheme>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let code_opt: Option<i64> = trimmed.parse().ok();
    let like_pattern = format!("%{}%", trimmed);

    let search_limit = crate::nav_sync::config::NavSyncConfig::load().search_limit.max(1);
    let mut stmt = conn.prepare_cached(
        "SELECT scheme_code, isin_growth, isin_reinv, scheme_name, plan, option, amc_name, category, raw_category, raw_json, status FROM schemes WHERE (?1 IS NOT NULL AND scheme_code = ?1) OR isin_growth = ?2 OR isin_reinv = ?2 OR scheme_name LIKE ?3 COLLATE NOCASE OR amc_name LIKE ?3 COLLATE NOCASE ORDER BY scheme_name ASC LIMIT ?4",
    )?;

    let rows = stmt.query_map(params![code_opt, trimmed, like_pattern, search_limit], |row| {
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
            status: row.get(10)?,
        })
    })?;

    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_test_db() -> Connection {
        let conn = Connection::open_in_memory().expect("Failed to open in-memory SQLite DB");
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/migrations/001_schema.sql"
        )))
        .expect("Failed to apply 001_schema.sql");
        ensure_scheme_lifecycle_columns(&conn).unwrap();
        conn
    }

    fn make_scheme(code: i64, isin: &str, name: &str) -> SchemeRecord {
        (
            code,
            isin.to_string(),
            String::new(),
            name.to_string(),
            "Direct Plan".to_string(),
            "Growth Option".to_string(),
            "Test AMC".to_string(),
            "Equity".to_string(),
            "Open Ended".to_string(),
            "{}".to_string(),
        )
    }

    #[test]
    fn test_conditional_nav_upsert_skips_unchanged_and_updates_revised() {
        let mut conn = setup_test_db();
        let schemes = vec![make_scheme(122639, "INF879O01027", "Parag Parikh Flexi Cap")];
        let navs = vec![
            (122639, "2026-12-18".to_string(), 96.44, None, None),
            (122639, "2026-12-19".to_string(), 97.10, None, None),
        ];

        // 1. Initial insert -> 2 inserted, 0 updated
        let c1 = upsert_nav_batch(&mut conn, &schemes, &navs).unwrap();
        assert_eq!(c1.inserted, 2);
        assert_eq!(c1.updated, 0);

        // 2. Re-running identical values -> 0 inserted, 0 updated (zero unnecessary writes)
        let c2 = upsert_nav_batch(&mut conn, &schemes, &navs).unwrap();
        assert_eq!(c2.inserted, 0);
        assert_eq!(c2.updated, 0);

        // 3. AMC revises 2026-12-19 NAV from 97.10 to 97.25 -> 0 inserted, 1 updated
        let revised = vec![
            (122639, "2026-12-18".to_string(), 96.44, None, None),
            (122639, "2026-12-19".to_string(), 97.25, None, None),
        ];
        let c3 = upsert_nav_batch(&mut conn, &schemes, &revised).unwrap();
        assert_eq!(c3.inserted, 0);
        assert_eq!(c3.updated, 1);

        let hist = get_scheme_nav_history(&conn, 122639, None, None).unwrap();
        assert!((hist[1].nav - 97.25).abs() < 1e-6);
    }

    #[test]
    fn test_100_day_lifecycle_active_closed_reactivated_and_per_fund_lag() {
        let cfg_dir = std::env::temp_dir().join("mf_test_nav_lifecycle_guard");
        let _ = std::fs::remove_dir_all(&cfg_dir);
        crate::config_loader::with_isolated_test_config_dir(&cfg_dir, false);
        std::fs::write(cfg_dir.join("nav_sync.json"), r#"{"min_rows_for_lifecycle_update": 100}"#).unwrap();

        let mut conn = setup_test_db();
        let ref_date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();

        let schemes = vec![
            make_scheme(1001, "INF000000001", "Active Fund A"),
            make_scheme(1002, "INF000000002", "Lagging Active Fund B"),
            make_scheme(1003, "INF000000003", "Boundary 90d Fund C"),
            make_scheme(1004, "INF000000004", "Old Closed Fund D"),
        ];

        let navs = vec![
            // Fund A: fresh NAV yesterday (2026-12-20)
            (1001, "2026-12-20".to_string(), 150.0, None, None),
            // Fund B: lagging by 10 days (2026-12-11) -> still active (<100d), should drive per-fund backfill
            (1002, "2026-12-11".to_string(), 200.0, None, None),
            // Fund C: missing in 85-day window (90 days old = 2026-09-22), but WITHIN 100-day grace buffer!
            (1003, "2026-09-22".to_string(), 80.0, None, None),
            // Fund D: 120 days old (2026-08-23) -> missing in 85d + 15d prior -> must become 'closed'
            (1004, "2026-08-23".to_string(), 50.0, None, None),
        ];

        upsert_nav_batch(&mut conn, &schemes, &navs).unwrap();

        // Guard must reject lifecycle refresh when window rows are below min_rows_for_lifecycle_update
        assert!(refresh_scheme_lifecycle_statuses(&mut conn, ref_date).is_err());

        std::thread::sleep(std::time::Duration::from_millis(15));
        std::fs::write(cfg_dir.join("nav_sync.json"), r#"{"min_rows_for_lifecycle_update": 1}"#).unwrap();

        let stats1 = refresh_scheme_lifecycle_statuses(&mut conn, ref_date).unwrap();
        assert_eq!(stats1.closed_count, 1, "Only Fund D (>100d) should close");
        assert_eq!(stats1.reactivated_count, 0);

        let fund_c = search_schemes(&conn, "1003").unwrap();
        assert_eq!(
            fund_c[0].status, "active",
            "90d-old fund must remain active under 100-day rule"
        );

        let fund_d = search_schemes(&conn, "1004").unwrap();
        assert_eq!(fund_d[0].status, "closed");

        // Oldest active/reactivated scheme max date must be Fund C (2026-09-22), ignoring closed Fund D (2026-08-23)
        let oldest_active = get_oldest_active_scheme_max_date(&conn).unwrap();
        assert_eq!(
            oldest_active,
            Some(NaiveDate::from_ymd_opt(2026, 9, 22).unwrap())
        );

        // Now Fund D posts a new NAV on 2026-12-20 -> must transition from 'closed' to 'reactivated'
        upsert_nav_batch(
            &mut conn,
            &[],
            &[(1004, "2026-12-20".to_string(), 51.5, None, None)],
        )
        .unwrap();

        let stats2 = refresh_scheme_lifecycle_statuses(&mut conn, ref_date).unwrap();
        assert_eq!(stats2.reactivated_count, 1);

        let fund_d_after = search_schemes(&conn, "1004").unwrap();
        assert_eq!(fund_d_after[0].status, "reactivated");

        let mut prior_closed = HashMap::new();
        prior_closed.insert(1004, NaiveDate::from_ymd_opt(2026, 8, 23).unwrap());
        let catchup = get_reactivated_catchup_ranges(&conn, &prior_closed, NaiveDate::from_ymd_opt(2026, 9, 27).unwrap()).unwrap();
        assert_eq!(catchup, vec![(NaiveDate::from_ymd_opt(2026, 8, 24).unwrap(), NaiveDate::from_ymd_opt(2026, 9, 26).unwrap())]);

        let holes = detect_active_nav_holes(&conn, 5).unwrap();
        assert_eq!(holes, vec![(NaiveDate::from_ymd_opt(2026, 8, 24).unwrap(), NaiveDate::from_ymd_opt(2026, 12, 19).unwrap())]);
        let _ = std::fs::remove_dir_all(&cfg_dir);
    }

    #[test]
    fn test_carry_forward_nav_on_weekend_and_staleness_flag() {
        let mut conn = setup_test_db();
        let schemes = vec![make_scheme(122639, "INF879O01027", "Parag Parikh Flexi Cap")];
        let navs = vec![(122639, "2026-12-18".to_string(), 96.44, None, None)]; // Friday
        upsert_nav_batch(&mut conn, &schemes, &navs).unwrap();

        // Sunday 2026-12-20 (2 days after Friday) -> resolves to Friday NAV, not stale
        let sun = get_nav_on_or_before(&conn, 122639, "2026-12-20")
            .unwrap()
            .unwrap();
        assert_eq!(sun.resolved_nav_date, "2026-12-18");
        assert!((sun.nav - 96.44).abs() < 1e-6);
        assert_eq!(sun.days_stale, 2);
        assert!(!sun.is_stale);

        // 7 days later (2026-12-25) -> resolves to Friday NAV, flagged stale (>5 days)
        let late = get_nav_on_or_before(&conn, 122639, "2026-12-25")
            .unwrap()
            .unwrap();
        assert_eq!(late.days_stale, 7);
        assert!(late.is_stale);
    }

    #[test]
    fn test_sync_runs_audit_log_and_health_report() {
        let mut conn = setup_test_db();
        let ref_date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();

        let run_id = start_sync_run(&conn, "startup", Some("2026-09-27"), Some("2026-12-21")).unwrap();
        upsert_nav_batch(
            &mut conn,
            &[make_scheme(122639, "INF879O01027", "Parag Parikh Flexi Cap")],
            &[(122639, "2026-12-20".to_string(), 96.44, None, None)],
        )
        .unwrap();
        finish_sync_run(
            &mut conn,
            run_id,
            Some("2026-09-27"),
            Some("2026-12-21"),
            1,
            UpsertCounts {
                inserted: 1,
                updated: 0,
            },
            None,
        )
        .unwrap();

        let held = vec![
            (
                "INF879O01027".to_string(),
                Some(122639),
                "Parag Parikh Flexi Cap".to_string(),
            ),
            (
                "INF999999999".to_string(),
                None,
                "Missing Held Fund".to_string(),
            ),
        ];

        let health = get_sync_health_report(&conn, ref_date, &held).unwrap();
        assert_eq!(health.latest_nav_date.as_deref(), Some("2026-12-20"));
        assert_eq!(health.active_schemes, 1);
        assert_eq!(health.last_successful_run.unwrap().rows_inserted, 1);
        assert_eq!(health.stale_portfolio_schemes.len(), 1);
        assert_eq!(health.stale_portfolio_schemes[0].isin, "INF999999999");
        assert_eq!(health.stale_portfolio_schemes[0].status, "unmapped");

        let orphan_id = start_sync_run(&conn, "scheduled_morning_ist", Some("2026-10-06"), Some("2026-12-30")).unwrap();
        let tmp_p = std::env::temp_dir().join("mf_test_orphan_sync.db");
        let _ = std::fs::remove_file(&tmp_p);
        let c_file = init_db(&tmp_p).unwrap();
        start_sync_run(&c_file, "scheduled_morning_ist", Some("2026-10-06"), Some("2026-12-30")).unwrap();
        drop(c_file);
        let c_reopen = init_db(&tmp_p).unwrap();
        let st: String = c_reopen.query_row("SELECT status FROM sync_runs WHERE id = 1", [], |r| r.get(0)).unwrap();
        assert_eq!(st, "failed");
        let _ = (orphan_id, std::fs::remove_file(&tmp_p));
    }
}
