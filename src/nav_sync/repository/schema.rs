use rusqlite::{Connection, Result};
use serde::Serialize;
use std::path::Path;
use tracing::{debug, info};

pub type SchemeRecord = (i64, String, String, String, String, String, String, String, String, String);
pub type NavRecord = (i64, String, f64, Option<f64>, Option<f64>);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpsertCounts { pub inserted: usize, pub updated: usize }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct LifecycleTransitionStats { pub reactivated_count: usize, pub closed_count: usize }

#[derive(Debug, Clone, Serialize)]
pub struct SyncRunRecord {
    pub id: i64, pub trigger_type: String, pub from_date: Option<String>, pub to_date: Option<String>,
    pub rows_parsed: i64, pub rows_inserted: i64, pub rows_updated: i64, pub status: String,
    pub error_message: Option<String>, pub started_at: String, pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncHealthReport {
    pub latest_nav_date: Option<String>, pub total_schemes: i64, pub active_schemes: i64,
    pub reactivated_schemes: i64, pub closed_schemes: i64, pub total_nav_rows: i64,
    pub last_successful_run: Option<SyncRunRecord>, pub recent_runs: Vec<SyncRunRecord>,
    pub stale_portfolio_schemes: Vec<StalePortfolioScheme>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StalePortfolioScheme {
    pub isin: String, pub scheme_code: Option<i64>, pub fund_name: String,
    pub status: String, pub latest_nav_date: Option<String>,
}

pub fn open_readonly_nav_db<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let cache_kb = crate::nav_sync::config::NavSyncConfig::load().readonly_cache_kb.max(1000);
    conn.execute_batch(&format!("PRAGMA query_only = ON; PRAGMA busy_timeout = 10000; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{cache_kb};"))?;
    Ok(conn)
}

pub fn init_db<P: AsRef<Path>>(db_path: P) -> Result<Connection> {
    let path_ref = db_path.as_ref();
    debug!(path = ?path_ref, "Opening and initializing AMFI NAV SQLite database");
    let conn = Connection::open(path_ref)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -32000;")?;
    let schemes_exists: bool = conn.query_row("SELECT COUNT(*) > 0 FROM sqlite_master WHERE type='table' AND name='schemes'", [], |r| r.get(0)).unwrap_or(false);
    if schemes_exists { ensure_scheme_lifecycle_columns(&conn)?; }
    conn.execute_batch(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/001_schema.sql")))?;
    ensure_scheme_lifecycle_columns(&conn)?;
    let stale_runs = conn.execute(
        "UPDATE sync_runs SET status = 'failed', error_message = COALESCE(error_message, 'Interrupted by server restart'), finished_at = datetime('now') WHERE status = 'running'",
        [],
    )?;
    if stale_runs > 0 {
        info!(stale_runs, "Marked interrupted sync_runs rows as failed on startup");
    }
    info!("AMFI NAV database schema and WAL PRAGMAs ready");
    Ok(conn)
}

pub fn ensure_scheme_lifecycle_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(schemes);")?;
    let cols: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(1))?.filter_map(Result::ok).collect();
    if !cols.iter().any(|c| c == "amc_id") {
        conn.execute("ALTER TABLE schemes ADD COLUMN amc_id INTEGER NOT NULL DEFAULT 0;", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_schemes_amc_id ON schemes(amc_id);", [])?;
    }
    let mut amc_st = conn.prepare("SELECT DISTINCT amc_name FROM schemes WHERE amc_id = 0 AND TRIM(amc_name) != ''")?;
    let unhashed: Vec<String> = amc_st.query_map([], |r| r.get::<_, String>(0))?.filter_map(Result::ok).collect();
    for name in unhashed {
        let id = crate::utils::compute_amc_id(&name);
        if id != 0 {
            conn.execute("UPDATE schemes SET amc_id = ?1 WHERE amc_name = ?2 AND amc_id = 0", rusqlite::params![id, name])?;
        }
    }
    if !cols.iter().any(|c| c == "status") {
        conn.execute("ALTER TABLE schemes ADD COLUMN status TEXT NOT NULL DEFAULT 'active';", [])?;
        conn.execute("CREATE INDEX IF NOT EXISTS idx_schemes_status ON schemes(status);", [])?;
    }
    if !cols.iter().any(|c| c == "status_updated_at") {
        conn.execute("ALTER TABLE schemes ADD COLUMN status_updated_at TEXT NOT NULL DEFAULT '';", [])?;
        conn.execute("UPDATE schemes SET status_updated_at = datetime('now') WHERE status_updated_at = '';", [])?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS scheme_isin_links (
            isin TEXT NOT NULL, scheme_code INTEGER NOT NULL, priority INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'confirmed' CHECK (status IN ('confirmed', 'pending_review', 'ignored')),
            reason TEXT NOT NULL DEFAULT '', ai_hint_json TEXT NOT NULL DEFAULT '', confirmed_by TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (isin, scheme_code),
            FOREIGN KEY (scheme_code) REFERENCES schemes(scheme_code) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_scheme_isin_links_status ON scheme_isin_links(status, isin);"
    )?;
    let mut l_st = conn.prepare("PRAGMA table_info(scheme_isin_links);")?;
    let l_cols: Vec<String> = l_st.query_map([], |r| r.get::<_, String>(1))?.filter_map(Result::ok).collect();
    if !l_cols.iter().any(|c| c == "ai_hint_json") {
        conn.execute("ALTER TABLE scheme_isin_links ADD COLUMN ai_hint_json TEXT NOT NULL DEFAULT '';", [])?;
    }
    Ok(())
}
