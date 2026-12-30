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
        ("transactions", "cas_import_id", "ALTER TABLE transactions ADD COLUMN cas_import_id INTEGER;"),
        ("cas_imports", "file_name", "ALTER TABLE cas_imports ADD COLUMN file_name TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_name", "ALTER TABLE cas_imports ADD COLUMN investor_name TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_email", "ALTER TABLE cas_imports ADD COLUMN investor_email TEXT NOT NULL DEFAULT '';"),
        ("cas_imports", "investor_pan", "ALTER TABLE cas_imports ADD COLUMN investor_pan TEXT NOT NULL DEFAULT '';"),
    ] {
        let mut st = conn.prepare(&format!("PRAGMA table_info({tbl});")).map_err(|e| e.to_string())?;
        let cols: Vec<String> = st.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        if !cols.iter().any(|c| c == col) { let _ = conn.execute(ddl, []); }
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
