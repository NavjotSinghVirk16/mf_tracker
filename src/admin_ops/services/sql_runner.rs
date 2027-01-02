use rusqlite::{Connection, types::ValueRef};
use serde::Serialize;

#[derive(Serialize)]
pub struct AdminSqlResponse {
    pub target_db: String,
    pub is_query: bool,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub rows_affected: usize,
    pub truncated: bool,
    pub message: String,
}

pub fn execute_sql_on_conn(conn: &Connection, target_db: &str, sql: &str) -> Result<AdminSqlResponse, String> {
    let max_rows = crate::admin_ops::config::AdminOpsConfig::load().max_sql_rows.max(1);
    let mut stmt = conn.prepare(sql).map_err(|e| format!("SQL prepare error: {e}"))?;
    let col_count = stmt.column_count();
    if col_count == 0 {
        drop(stmt);
        let affected = conn.execute(sql, []).map_err(|e| format!("SQL statement error: {e}"))?;
        return Ok(AdminSqlResponse {
            target_db: target_db.into(), is_query: false, columns: Vec::new(), rows: Vec::new(),
            rows_affected: affected, truncated: false, message: format!("Statement executed ({affected} row(s) affected)."),
        });
    }
    let columns: Vec<String> = (0..col_count).map(|i| stmt.column_name(i).unwrap_or("col").to_string()).collect();
    let redacted_cols: Vec<bool> = columns.iter().map(|c| {
        matches!(c.trim().to_ascii_lowercase().as_str(), "portfolio_key_hex" | "password_hash" | "db_salt_hex" | "imap_app_password" | "cas_pdf_password" | "vault_password" | "gemini_api_key")
    }).collect();
    let mut rows_iter = stmt.query([]).map_err(|e| format!("SQL query error: {e}"))?;
    let (mut rows, mut truncated) = (Vec::new(), false);
    while let Some(row) = rows_iter.next().map_err(|e| format!("SQL row fetch error: {e}"))? {
        if rows.len() >= max_rows { truncated = true; break; }
        let vals = (0..col_count).map(|i| {
            let v = row.get_ref(i).unwrap_or(ValueRef::Null);
            if redacted_cols[i] && !matches!(v, ValueRef::Null) {
                return serde_json::json!("[REDACTED]");
            }
            match v {
                ValueRef::Null => serde_json::Value::Null,
                ValueRef::Integer(n) => serde_json::json!(n),
                ValueRef::Real(f) => serde_json::json!(f),
                ValueRef::Text(t) => serde_json::json!(String::from_utf8_lossy(t).to_string()),
                ValueRef::Blob(b) => serde_json::json!(format!("<BLOB {} bytes>", b.len())),
            }
        }).collect();
        rows.push(vals);
    }
    let row_len = rows.len();
    let msg = if truncated { format!("Returned first {max_rows} rows (truncated at limit).") } else { format!("Returned {row_len} row(s).") };
    Ok(AdminSqlResponse {
        target_db: target_db.into(), is_query: true, columns, rows,
        rows_affected: row_len, truncated, message: msg,
    })
}
