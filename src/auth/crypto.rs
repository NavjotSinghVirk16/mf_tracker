use argon2::Argon2;
use rusqlite::Connection;
use std::path::Path;

const AUTH_DB_DOMAIN_SALT: &[u8] = b"mf_tracker_auth_db_v1_salt_2026";

pub fn derive_sqlcipher_hex_key(secret: &str, salt: &[u8]) -> Result<String, String> {
    let mut output_key = [0u8; 32];
    Argon2::default()
        .hash_password_into(secret.as_bytes(), salt, &mut output_key)
        .map_err(|e| format!("Argon2 key derivation failed: {e}"))?;
    Ok(hex::encode(output_key))
}

pub fn open_encrypted_db<P: AsRef<Path>>(db_path: P, hex_key: &str) -> Result<Connection, String> {
    if hex_key.len() != 64 || !hex_key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid SQLCipher raw key: expected 64 hex characters".to_string());
    }
    let conn = Connection::open(db_path).map_err(|e| format!("Failed to open SQLite file: {e}"))?;
    conn.execute_batch(&format!("PRAGMA key = \"x'{hex_key}'\";"))
        .map_err(|e| format!("Failed applying SQLCipher PRAGMA key: {e}"))?;
    conn.query_row("SELECT count(*) FROM sqlite_master;", [], |r| r.get::<_, i64>(0))
        .map_err(|e| format!("SQLCipher unlock failed (wrong credentials or corrupted DB): {e}"))?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON;")
        .map_err(|e| format!("Failed configuring SQLite PRAGMAs: {e}"))?;
    Ok(conn)
}

pub fn open_service_encrypted_db(db_filename: &str, salt: &[u8]) -> Result<Connection, String> {
    let data_dir = std::env::var("DATA_DIR").unwrap_or_else(|_| "./data".into());
    let admin_user = std::env::var("ADMIN_USER").map_err(|_| "ADMIN_USER not set".to_string())?;
    let admin_pass = std::env::var("ADMIN_PASSWORD").map_err(|_| "ADMIN_PASSWORD not set".to_string())?;
    let hex_key = derive_sqlcipher_hex_key(&format!("{}:{}", admin_user.trim(), admin_pass), salt)?;
    open_encrypted_db(std::path::PathBuf::from(data_dir).join(db_filename), &hex_key)
}

pub fn init_auth_db<P: AsRef<Path>>(
    db_path: P,
    admin_user: &str,
    admin_password: &str,
) -> Result<Connection, String> {
    if admin_user.trim().is_empty() || admin_password.is_empty() {
        return Err("ADMIN_USER and ADMIN_PASSWORD must not be empty".to_string());
    }
    let combined_secret = format!("{}:{}", admin_user.trim(), admin_password);
    let hex_key = derive_sqlcipher_hex_key(&combined_secret, AUTH_DB_DOMAIN_SALT)?;
    let conn = open_encrypted_db(db_path, &hex_key)?;
    conn.execute_batch(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/002_auth_schema.sql"
    )))
    .map_err(|e| format!("Failed applying 002_auth_schema.sql: {e}"))?;
    super::users::repository::users::ensure_user_profile_columns(&conn)?;
    Ok(conn)
}
