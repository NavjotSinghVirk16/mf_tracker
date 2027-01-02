use crate::state::open_encrypted_db;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::trace;

pub fn user_portfolio_db_path<P: AsRef<Path>>(data_dir: P, user_id: &str) -> PathBuf {
    let safe: String = user_id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    data_dir.as_ref().join("users").join(format!("portfolio_{safe}.db"))
}

pub fn init_user_portfolio_db<P: AsRef<Path>>(db_path: P, hex_key: &str) -> Result<Connection, String> {
    if let Some(parent) = db_path.as_ref().parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating user DB dir: {e}"))?;
    }
    let path_ref = db_path.as_ref();
    trace!(path = ?path_ref, "Unlocking SQLCipher user portfolio database");
    let conn = open_encrypted_db(path_ref, hex_key)?;
    conn.execute_batch(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/003_portfolio_schema.sql")))
        .map_err(|e| format!("Failed applying 003_portfolio_schema.sql: {e}"))?;

    for (tbl, col, ddl) in [
        ("folios", "amc_id", "ALTER TABLE folios ADD COLUMN amc_id INTEGER NOT NULL DEFAULT 0;"),
        ("transactions", "amc_id", "ALTER TABLE transactions ADD COLUMN amc_id INTEGER NOT NULL DEFAULT 0;"),
        ("transactions", "cas_import_id", "ALTER TABLE transactions ADD COLUMN cas_import_id INTEGER;"),
        ("transactions", "reversed_tx_fingerprint", "ALTER TABLE transactions ADD COLUMN reversed_tx_fingerprint TEXT;"),
        ("transactions", "review_status", "ALTER TABLE transactions ADD COLUMN review_status TEXT NOT NULL DEFAULT 'confirmed';"),
        ("transactions", "review_reason", "ALTER TABLE transactions ADD COLUMN review_reason TEXT NOT NULL DEFAULT '';"),
        ("transactions", "confidence_level", "ALTER TABLE transactions ADD COLUMN confidence_level TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "file_name", "ALTER TABLE cas_imports ADD COLUMN file_name TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_name", "ALTER TABLE cas_imports ADD COLUMN investor_name TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_email", "ALTER TABLE cas_imports ADD COLUMN investor_email TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_pan", "ALTER TABLE cas_imports ADD COLUMN investor_pan TEXT NOT NULL DEFAULT '';"),
    ] {
        let mut st = conn.prepare(&format!("PRAGMA table_info({tbl});")).map_err(|e| e.to_string())?;
        let cols: Vec<String> = st.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        if !cols.iter().any(|c| c == col) { let _ = conn.execute(ddl, []); }
    }
    let snap_sql: String = conn.query_row("SELECT sql FROM sqlite_master WHERE type='table' AND name='tx_review_snapshots'", [], |r| r.get(0)).unwrap_or_default();
    if snap_sql.contains("tx_id               INTEGER PRIMARY KEY") || snap_sql.contains("tx_id INTEGER PRIMARY KEY") {
        let _ = conn.execute_batch("DROP TABLE IF EXISTS tx_review_snapshots;");
    }
    let _ = conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tx_review_snapshots (tx_id INTEGER NOT NULL, page_no INTEGER NOT NULL DEFAULT 1, image_mime TEXT NOT NULL DEFAULT 'image/jpeg', image_blob BLOB NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')), PRIMARY KEY (tx_id, page_no), FOREIGN KEY (tx_id) REFERENCES transactions(id) ON DELETE CASCADE);
         CREATE TABLE IF NOT EXISTS cas_identity_rules (rule_key TEXT PRIMARY KEY, pan TEXT NOT NULL DEFAULT '', investor_name TEXT NOT NULL DEFAULT '', investor_email TEXT NOT NULL DEFAULT '', policy TEXT NOT NULL DEFAULT 'pending' CHECK (policy IN ('allow', 'reject', 'pending')), updated_at TEXT NOT NULL DEFAULT (datetime('now')));
         CREATE TABLE IF NOT EXISTS staged_cas_batches (id INTEGER PRIMARY KEY AUTOINCREMENT, rule_key TEXT NOT NULL, source TEXT NOT NULL DEFAULT 'manual', file_name TEXT NOT NULL DEFAULT '', file_hash TEXT NOT NULL DEFAULT '', investor_name TEXT NOT NULL DEFAULT '', investor_email TEXT NOT NULL DEFAULT '', investor_pan TEXT NOT NULL DEFAULT '', statement_from TEXT NOT NULL DEFAULT '', statement_to TEXT NOT NULL DEFAULT '', mismatches_json TEXT NOT NULL DEFAULT '[]', created_at TEXT NOT NULL DEFAULT (datetime('now')), updated_at TEXT NOT NULL DEFAULT (datetime('now')));
         CREATE INDEX IF NOT EXISTS idx_staged_cas_rule ON staged_cas_batches(rule_key);
         CREATE TABLE IF NOT EXISTS staged_cas_transactions (id INTEGER PRIMARY KEY AUTOINCREMENT, batch_id INTEGER NOT NULL, rule_key TEXT NOT NULL, tx_fingerprint TEXT NOT NULL UNIQUE, payload_json TEXT NOT NULL, FOREIGN KEY (batch_id) REFERENCES staged_cas_batches(id) ON DELETE CASCADE);
         CREATE INDEX IF NOT EXISTS idx_staged_tx_rule ON staged_cas_transactions(rule_key);"
    );
    let folios_sql: String = conn.query_row("SELECT sql FROM sqlite_master WHERE type='table' AND name='folios'", [], |r| r.get(0)).unwrap_or_default();
    if folios_sql.contains("UNIQUE(folio_no, amc_name)") {
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             BEGIN IMMEDIATE;
             CREATE TABLE folios_v2 (id INTEGER PRIMARY KEY AUTOINCREMENT, folio_no TEXT NOT NULL, amc_id INTEGER NOT NULL DEFAULT 0, amc_name TEXT NOT NULL DEFAULT '', registrar TEXT NOT NULL DEFAULT '', investor_name TEXT NOT NULL DEFAULT '', pan TEXT NOT NULL DEFAULT '', kyc_status TEXT NOT NULL DEFAULT '', updated_at TEXT NOT NULL DEFAULT (datetime('now')), UNIQUE(folio_no, amc_id));
             INSERT OR IGNORE INTO folios_v2 (folio_no, amc_id, amc_name, registrar, investor_name, pan, kyc_status, updated_at) SELECT folio_no, amc_id, amc_name, registrar, investor_name, pan, kyc_status, updated_at FROM folios ORDER BY id ASC;
             UPDATE transactions SET folio_id = (SELECT f2.id FROM folios_v2 f2 JOIN folios f1 ON f1.folio_no = f2.folio_no AND f1.amc_id = f2.amc_id WHERE f1.id = transactions.folio_id);
             DROP TABLE folios;
             ALTER TABLE folios_v2 RENAME TO folios;
             CREATE INDEX IF NOT EXISTS idx_folios_folio_no ON folios(folio_no);
             COMMIT;
             PRAGMA foreign_keys = ON;"
        ).map_err(|e| format!("Failed migrating folios table to UNIQUE(folio_no, amc_id): {e}"))?;
    }
    Ok(conn)
}
pub struct SqlCipherVaultProvider {
    pub data_dir: PathBuf,
}

impl crate::state::VaultProvider for SqlCipherVaultProvider {
    fn init_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String> {
        init_user_portfolio_db(user_portfolio_db_path(&self.data_dir, user_id), hex_key)
    }

    fn open_readonly_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String> {
        let db_path = user_portfolio_db_path(&self.data_dir, user_id);
        if !db_path.exists() {
            return Err("Owner has not initialized their portfolio yet".into());
        }
        let conn = open_encrypted_db(&db_path, hex_key)?;
        conn.execute_batch("PRAGMA query_only = ON;")
            .map_err(|e| format!("Read-only PRAGMA failed: {e}"))?;
        Ok(conn)
    }

    fn vault_size_and_delete(&self, user_id: &str, delete: bool) -> u64 {
        let db_path = user_portfolio_db_path(&self.data_dir, user_id);
        let size = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        if delete {
            let _ = fs::remove_file(&db_path);
            let _ = fs::remove_file(format!("{}-wal", db_path.display()));
            let _ = fs::remove_file(format!("{}-shm", db_path.display()));
        }
        size
    }
}
