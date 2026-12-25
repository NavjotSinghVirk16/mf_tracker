use std::collections::HashMap;
use std::path::Path;

use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use serde::Serialize;
use tracing::{debug, info, trace, warn};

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
/// `(scheme_code, iso_date, nav_value, repurchase_price, sale_price)`
pub type NavRecord = (i64, String, f64, Option<f64>, Option<f64>);

/// Domain model returned by scheme search queries.
#[derive(Debug, Clone, PartialEq, Serialize)]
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
    pub status: String,
}

/// Domain model returned by NAV history queries.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NavPoint {
    pub nav_date: String,
    pub nav: f64,
    pub repurchase_price: Option<f64>,
    pub sale_price: Option<f64>,
}

/// Carry-forward NAV lookup result (resolves weekends/holidays to the most recent prior NAV).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CarryForwardNav {
    pub scheme_code: i64,
    pub requested_date: String,
    pub resolved_nav_date: String,
    pub nav: f64,
    pub days_stale: i64,
    pub is_stale: bool,
}

/// Counters returned by `upsert_nav_batch`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpsertCounts {
    pub inserted: usize,
    pub updated: usize,
}

/// Summary of 100-day scheme lifecycle transitions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LifecycleTransitionStats {
    pub reactivated_count: usize,
    pub closed_count: usize,
}

/// Audit log row from `sync_runs`.
#[derive(Debug, Clone, Serialize)]
pub struct SyncRunRecord {
    pub id: i64,
    pub trigger_type: String,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub rows_parsed: i64,
    pub rows_inserted: i64,
    pub rows_updated: i64,
    pub status: String,
    pub error_message: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// Health diagnostics payload returned by `GET /api/health/sync`.
#[derive(Debug, Clone, Serialize)]
pub struct SyncHealthReport {
    pub latest_nav_date: Option<String>,
    pub total_schemes: i64,
    pub active_schemes: i64,
    pub reactivated_schemes: i64,
    pub closed_schemes: i64,
    pub total_nav_rows: i64,
    pub last_successful_run: Option<SyncRunRecord>,
    pub recent_runs: Vec<SyncRunRecord>,
    pub stale_portfolio_schemes: Vec<StalePortfolioScheme>,
}

/// Alert item when a user's held portfolio scheme has no recent NAV.
#[derive(Debug, Clone, Serialize)]
pub struct StalePortfolioScheme {
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub status: String,
    pub latest_nav_date: Option<String>,
}

/// Opens a fast concurrent read-only WAL connection to `amfi_nav.db` so UI queries
/// never block on the background AMFI sync writer Mutex.
pub fn open_readonly_nav_db<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let cache_kb = crate::nav_sync::config::NavSyncConfig::load().readonly_cache_kb.max(1000);
    conn.execute_batch(&format!(
        "PRAGMA query_only = ON; PRAGMA busy_timeout = 10000; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{cache_kb};"
    ))?;
    Ok(conn)
}

/// Opens (or creates) the SQLite database at `db_path`, applies WAL & concurrency PRAGMAs,
/// runs `migrations/001_schema.sql`, and ensures backwards-compatible columns on existing DBs.
pub fn init_db<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let path_ref = db_path.as_ref();
    debug!(path = ?path_ref, "Opening and initializing AMFI NAV SQLite database");
    let conn = Connection::open(path_ref)?;

    // Configure SQLite for concurrent reads alongside background sync writes,
    // keeping temp B-trees (GROUP BY / ORDER BY) in RAM instead of container /tmp
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;
        PRAGMA cache_size = -32000;
        ",
    )?;

    // If `schemes` already exists from an older schema, add `status` / `status_updated_at`
    // BEFORE `001_schema.sql` runs `CREATE INDEX idx_schemes_status ON schemes(status)`
    let schemes_exists: bool = conn
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='schemes'",
            [],

            |r| r.get(0),
        )
        .unwrap_or(false);
    if schemes_exists {
        ensure_scheme_lifecycle_columns(&conn)?;
    }

    // Execute schema DDL from migrations/001_schema.sql
    conn.execute_batch(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/001_schema.sql"
    )))?;

    ensure_scheme_lifecycle_columns(&conn)?;
    info!("AMFI NAV database schema and WAL PRAGMAs ready");

    Ok(conn)
}

/// Adds `status` and `status_updated_at` to existing `schemes` tables if missing.
pub fn ensure_scheme_lifecycle_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(schemes);")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();

    if !cols.iter().any(|c| c == "status") {
        conn.execute(
            "ALTER TABLE schemes ADD COLUMN status TEXT NOT NULL DEFAULT 'active';",
            [],
        )?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_schemes_status ON schemes(status);",
            [],
        )?;
    }

    if !cols.iter().any(|c| c == "status_updated_at") {
        conn.execute(
            "ALTER TABLE schemes ADD COLUMN status_updated_at TEXT NOT NULL DEFAULT '';",
            [],
        )?;
        conn.execute(
            "UPDATE schemes SET status_updated_at = datetime('now') WHERE status_updated_at = '';",
            [],
        )?;
    }

    Ok(())
}

/// Atomically upserts a batch of schemes and their daily NAV rows inside a single
/// `IMMEDIATE` write transaction (`TransactionBehavior::Immediate`) so concurrent writers
/// queue cleanly via `busy_timeout` instead of failing mid-upgrade with `SQLITE_BUSY`.
///
/// Design details:
/// - Deduplicates `schemes` in memory by `scheme_code` before touching SQLite.
/// - Preserves existing non-empty `isin_growth`, `isin_reinv`, `plan`, `option`, `amc_name`,
///   and `category` values if a subsequent feed omits them.
/// - Uses conditional `ON CONFLICT(scheme_code, nav_date) DO UPDATE` with
///   `WHERE ABS(nav_history.nav - excluded.nav) > 1e-6` so unchanged rows incur zero disk writes
///   while officially revised AMC NAVs overwrite stale figures.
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
    let closed_days = crate::nav_sync::config::NavSyncConfig::load().lifecycle_closed_days.max(1);
    let cutoff_str = (reference_date - chrono::Duration::days(closed_days))
        .format("%Y-%m-%d")
        .to_string();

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

/// Inserts a new `'running'` row in `sync_runs` and returns its row ID.
pub fn start_sync_run(
    conn: &Connection,
    trigger_type: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
) -> Result<i64> {
    conn.execute(
        "
        INSERT INTO sync_runs (trigger_type, from_date, to_date, status, started_at)
        VALUES (?1, ?2, ?3, 'running', datetime('now'))
        ",
        params![trigger_type, from_date, to_date],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Marks a `sync_runs` record as `'success'` or `'failed'` with row counts and timestamps.
pub fn finish_sync_run(
    conn: &Connection,
    run_id: i64,
    from_date: Option<&str>,
    to_date: Option<&str>,
    rows_parsed: usize,
    counts: UpsertCounts,
    error_message: Option<&str>,
) -> Result<()> {
    let status = if error_message.is_some() {
        "failed"
    } else {
        "success"
    };

    conn.execute(
        "
        UPDATE sync_runs
        SET from_date     = COALESCE(?1, from_date),
            to_date       = COALESCE(?2, to_date),
            rows_parsed   = ?3,
            rows_inserted = ?4,
            rows_updated  = ?5,
            status        = ?6,
            error_message = ?7,
            finished_at   = datetime('now')
        WHERE id = ?8
        ",
        params![
            from_date,
            to_date,
            rows_parsed as i64,
            counts.inserted as i64,
            counts.updated as i64,
            status,
            error_message,
            run_id,
        ],
    )?;
    Ok(())
}

/// Builds the complete `SyncHealthReport` for `GET /api/health/sync`, optionally checking
/// a list of portfolio-held `(isin, scheme_code, fund_name)` tuples for staleness (>5 days).
pub fn get_sync_health_report(
    conn: &Connection,
    reference_date: NaiveDate,
    held_schemes: &[(String, Option<i64>, String)],
) -> Result<SyncHealthReport> {
    let latest_nav_date: Option<String> = conn.query_row(
        "SELECT MAX(nav_date) FROM nav_history",
        [],
        |r| r.get(0),
    )?;

    let total_schemes: i64 =
        conn.query_row("SELECT COUNT(*) FROM schemes", [], |r| r.get(0))?;
    let active_schemes: i64 = conn.query_row(
        "SELECT COUNT(*) FROM schemes WHERE status = 'active'",
        [],
        |r| r.get(0),
    )?;
    let reactivated_schemes: i64 = conn.query_row(
        "SELECT COUNT(*) FROM schemes WHERE status = 'reactivated'",
        [],
        |r| r.get(0),
    )?;
    let closed_schemes: i64 = conn.query_row(
        "SELECT COUNT(*) FROM schemes WHERE status = 'closed'",
        [],
        |r| r.get(0),
    )?;
    let total_nav_rows: i64 =
        conn.query_row("SELECT COUNT(*) FROM nav_history", [], |r| r.get(0))?;

    let last_successful_run: Option<SyncRunRecord> = conn
        .query_row(
            "
            SELECT id, trigger_type, from_date, to_date, rows_parsed, rows_inserted,
                   rows_updated, status, error_message, started_at, finished_at
            FROM sync_runs
            WHERE status = 'success'
            ORDER BY id DESC
            LIMIT 1
            ",
            [],
            map_sync_run_row,
        )
        .optional()?;

    let runs_limit = crate::nav_sync::config::NavSyncConfig::load().recent_runs_limit.max(1);
    let mut runs_stmt = conn.prepare(
        "SELECT id, trigger_type, from_date, to_date, rows_parsed, rows_inserted, rows_updated, status, error_message, started_at, finished_at FROM sync_runs ORDER BY id DESC LIMIT ?1",
    )?;
    let recent_runs: Vec<SyncRunRecord> = runs_stmt
        .query_map(params![runs_limit], map_sync_run_row)?
        .collect::<Result<Vec<_>>>()?;

    let stale_days = crate::nav_sync::config::NavSyncConfig::load().stale_days_threshold.max(1);
    let stale_cutoff = (reference_date - chrono::Duration::days(stale_days))
        .format("%Y-%m-%d")
        .to_string();

    let mut stale_portfolio_schemes = Vec::new();
    for (isin, code_opt, fallback_name) in held_schemes {
        let resolved: Option<(i64, String, String, Option<String>)> = if let Some(code) = code_opt {
            conn.query_row(
                "
                SELECT s.scheme_code, s.scheme_name, s.status,
                       (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code)
                FROM schemes s
                WHERE s.scheme_code = ?1
                ",
                params![code],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
        } else {
            conn.query_row(
                "
                SELECT s.scheme_code, s.scheme_name, s.status,
                       (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code)
                FROM schemes s
                WHERE s.isin_growth = ?1 OR s.isin_reinv = ?1
                LIMIT 1
                ",
                params![isin.trim().to_uppercase()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
        };

        match resolved {
            Some((code, name, status, max_nav_opt)) => {
                let is_missing_or_old = max_nav_opt
                    .as_deref()
                    .map(|d| d < stale_cutoff.as_str())
                    .unwrap_or(true);
                if is_missing_or_old || status == "closed" {
                    stale_portfolio_schemes.push(StalePortfolioScheme {
                        isin: isin.clone(),
                        scheme_code: Some(code),
                        fund_name: name,
                        status,
                        latest_nav_date: max_nav_opt,
                    });
                }
            }
            None => {
                stale_portfolio_schemes.push(StalePortfolioScheme {
                    isin: isin.clone(),
                    scheme_code: *code_opt,
                    fund_name: fallback_name.clone(),
                    status: "unmapped".to_string(),
                    latest_nav_date: None,
                });
            }
        }
    }

    Ok(SyncHealthReport {
        latest_nav_date,
        total_schemes,
        active_schemes,
        reactivated_schemes,
        closed_schemes,
        total_nav_rows,
        last_successful_run,
        recent_runs,
        stale_portfolio_schemes,
    })
}

fn map_sync_run_row(r: &rusqlite::Row<'_>) -> Result<SyncRunRecord> {
    Ok(SyncRunRecord {
        id: r.get(0)?,
        trigger_type: r.get(1)?,
        from_date: r.get(2)?,
        to_date: r.get(3)?,
        rows_parsed: r.get(4)?,
        rows_inserted: r.get(5)?,
        rows_updated: r.get(6)?,
        status: r.get(7)?,
        error_message: r.get(8)?,
        started_at: r.get(9)?,
        finished_at: r.get(10)?,
    })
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
    }
}
