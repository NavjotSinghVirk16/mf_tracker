use super::schema::{StalePortfolioScheme, SyncHealthReport, SyncRunRecord, UpsertCounts};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Result, params};

pub fn start_sync_run(
    conn: &Connection,
    trigger_type: &str,
    from_date: Option<&str>,
    to_date: Option<&str>,
) -> Result<i64> {
    conn.execute("INSERT INTO sync_runs (trigger_type, from_date, to_date, status, started_at) VALUES (?1, ?2, ?3, 'running', datetime('now'))", params![trigger_type, from_date, to_date])?;
    Ok(conn.last_insert_rowid())
}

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
        "UPDATE sync_runs SET from_date = COALESCE(?1, from_date), to_date = COALESCE(?2, to_date), rows_parsed = ?3, rows_inserted = ?4, rows_updated = ?5, status = ?6, error_message = ?7, finished_at = datetime('now') WHERE id = ?8",
        params![from_date, to_date, rows_parsed as i64, counts.inserted as i64, counts.updated as i64, status, error_message, run_id],
    )?;
    Ok(())
}

fn map_sync_run_row(r: &rusqlite::Row<'_>) -> Result<SyncRunRecord> {
    let sa: String = r.get(9)?;
    let fa: Option<String> = r.get(10)?;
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
        started_at: crate::utils::utc_db_to_iso(&sa),
        finished_at: fa.map(|s| crate::utils::utc_db_to_iso(&s)),
    })
}

pub fn get_sync_health_report(
    conn: &Connection,
    reference_date: NaiveDate,
    held_schemes: &[(String, Option<i64>, String)],
) -> Result<SyncHealthReport> {
    let latest_nav_date: Option<String> =
        conn.query_row("SELECT MAX(nav_date) FROM nav_history", [], |r| r.get(0))?;
    let total_schemes: i64 = conn.query_row("SELECT COUNT(*) FROM schemes", [], |r| r.get(0))?;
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
    let last_successful_run: Option<SyncRunRecord> = conn.query_row("SELECT id, trigger_type, from_date, to_date, rows_parsed, rows_inserted, rows_updated, status, error_message, started_at, finished_at FROM sync_runs WHERE status = 'success' ORDER BY id DESC LIMIT 1", [], map_sync_run_row).optional()?;
    let runs_limit = crate::nav_sync::config::NavSyncConfig::load()
        .recent_runs_limit
        .max(1);
    let mut runs_stmt = conn.prepare("SELECT id, trigger_type, from_date, to_date, rows_parsed, rows_inserted, rows_updated, status, error_message, started_at, finished_at FROM sync_runs ORDER BY id DESC LIMIT ?1")?;
    let recent_runs: Vec<SyncRunRecord> = runs_stmt
        .query_map(params![runs_limit], map_sync_run_row)?
        .collect::<Result<Vec<_>>>()?;
    let stale_days = crate::nav_sync::config::NavSyncConfig::load()
        .stale_days_threshold
        .max(1);
    let stale_cutoff = (reference_date - chrono::Duration::days(stale_days))
        .format("%Y-%m-%d")
        .to_string();
    let mut stale_portfolio_schemes = Vec::new();
    for (isin, code_opt, fallback_name) in held_schemes {
        let resolved: Option<(i64, String, String, Option<String>)> = if let Some(code) = code_opt {
            conn.query_row("SELECT s.scheme_code, s.scheme_name, s.status, (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code) FROM schemes s WHERE s.scheme_code = ?1", params![code], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?
        } else {
            let clean_isin = isin.trim().to_uppercase();
            conn.query_row(
                super::isin_links::DETERMINISTIC_ISIN_SCHEME_SQL,
                params![clean_isin],
                |r| Ok((r.get(0)?, r.get(4)?, r.get(5)?, r.get(6)?)),
            )
            .optional()?
        };

        match resolved {
            Some((code, name, status, max_nav_opt))
                if max_nav_opt
                    .as_deref()
                    .map(|d| d < stale_cutoff.as_str())
                    .unwrap_or(true)
                    || status == "closed" =>
            {
                stale_portfolio_schemes.push(StalePortfolioScheme {
                    isin: isin.clone(),
                    scheme_code: Some(code),
                    fund_name: name,
                    status,
                    latest_nav_date: max_nav_opt,
                });
            }
            None => stale_portfolio_schemes.push(StalePortfolioScheme {
                isin: isin.clone(),
                scheme_code: *code_opt,
                fund_name: fallback_name.clone(),
                status: "unmapped".into(),
                latest_nav_date: None,
            }),
            _ => {}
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
