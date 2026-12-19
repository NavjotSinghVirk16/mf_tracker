use std::path::Path;

use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};

/// Static domain salt used to derive the 256-bit SQLCipher raw key for `auth.db`
/// from `ADMIN_USER` + `ADMIN_PASSWORD`.
const AUTH_DB_DOMAIN_SALT: &[u8] = b"mf_tracker_auth_db_v1_salt_2026";

/// Derives a 64-character hex string (32 bytes / 256 bits) via Argon2id
/// for SQLCipher `PRAGMA key = "x'<hex>'"`.
pub fn derive_sqlcipher_hex_key(secret: &str, salt: &[u8]) -> Result<String, String> {
    let mut output_key = [0u8; 32];
    Argon2::default()
        .hash_password_into(secret.as_bytes(), salt, &mut output_key)
        .map_err(|e| format!("Argon2 key derivation failed: {}", e))?;
    Ok(hex::encode(output_key))
}

/// Opens (or creates) a SQLCipher-encrypted SQLite database using a 64-char hex raw key.
/// Verifies immediately that the key is valid by querying `sqlite_master`.
pub fn open_encrypted_db<P: AsRef<Path>>(db_path: P, hex_key: &str) -> Result<Connection, String> {
    if hex_key.len() != 64 || !hex_key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Invalid SQLCipher raw key: expected 64 hex characters".to_string());
    }

    let conn = Connection::open(db_path).map_err(|e| format!("Failed to open SQLite file: {}", e))?;

    // `PRAGMA key` MUST be the very first statement executed on an encrypted connection
    let pragma_key = format!("PRAGMA key = \"x'{}'\";", hex_key);
    conn.execute_batch(&pragma_key)
        .map_err(|e| format!("Failed applying SQLCipher PRAGMA key: {}", e))?;

    // Force SQLCipher to read/initialize page 1 so wrong keys fail immediately here
    conn.query_row("SELECT count(*) FROM sqlite_master;", [], |r| r.get::<_, i64>(0))
        .map_err(|e| format!("SQLCipher unlock failed (wrong credentials or corrupted DB): {}", e))?;

    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA foreign_keys = ON;
        ",
    )
    .map_err(|e| format!("Failed configuring SQLite PRAGMAs: {}", e))?;

    Ok(conn)
}

/// Initializes `auth.db` encrypted with `ADMIN_USER` and `ADMIN_PASSWORD`.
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
    .map_err(|e| format!("Failed applying 002_auth_schema.sql: {}", e))?;

    Ok(conn)
}

/// Registers a new user in `auth.db` and returns their derived 64-hex SQLCipher key
/// so the caller can immediately create/initialize their encrypted `portfolio_<user_id>.db`.
pub fn register_user(conn: &Connection, user_id: &str, password: &str) -> Result<String, String> {
    let clean_id = normalize_user_id(user_id)?;
    if password.len() < 8 {
        return Err("Password must be at least 8 characters long".to_string());
    }

    // 1. Hash password for login verification
    let pw_salt = SaltString::generate(&mut OsRng);
    let password_hash = Argon2::default()
        .hash_password(password.as_bytes(), &pw_salt)
        .map_err(|e| format!("Password hashing failed: {}", e))?
        .to_string();

    // 2. Generate a random 16-byte salt dedicated to deriving the user's SQLCipher DB key
    let mut db_salt = [0u8; 16];
    OsRng.fill_bytes(&mut db_salt);
    let db_salt_hex = hex::encode(db_salt);

    let rows = conn
        .execute(
            "INSERT OR IGNORE INTO users (user_id, password_hash, db_salt_hex) VALUES (?1, ?2, ?3)",
            params![clean_id, password_hash, db_salt_hex],
        )
        .map_err(|e| format!("Database error registering user: {}", e))?;

    if rows == 0 {
        return Err(format!("User '{}' already exists", clean_id));
    }

    let user_secret = format!("{}:{}", clean_id, password);
    derive_sqlcipher_hex_key(&user_secret, &db_salt)
}

/// Verifies login credentials against `auth.db` and returns `(normalized_user_id, sqlcipher_hex_key)`.
pub fn verify_login_and_derive_key(
    conn: &Connection,
    user_id: &str,
    password: &str,
) -> Result<(String, String), String> {
    let clean_id = normalize_user_id(user_id)?;

    let record: Option<(String, String)> = conn
        .query_row(
            "SELECT password_hash, db_salt_hex FROM users WHERE user_id = ?1",
            params![clean_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| format!("Auth query failed: {}", e))?;

    let (stored_hash, db_salt_hex) =
        record.ok_or_else(|| "Invalid user ID or password".to_string())?;

    let parsed_hash = PasswordHash::new(&stored_hash)
        .map_err(|e| format!("Corrupted password hash in auth.db: {}", e))?;

    Argon2::default()
        .verify_password(password.as_bytes(), &parsed_hash)
        .map_err(|_| "Invalid user ID or password".to_string())?;

    let db_salt = hex::decode(&db_salt_hex)
        .map_err(|e| format!("Corrupted db_salt_hex in auth.db: {}", e))?;

    let user_secret = format!("{}:{}", clean_id, password);
    let hex_key = derive_sqlcipher_hex_key(&user_secret, &db_salt)?;

    Ok((clean_id, hex_key))
}

/// Sanitizes `user_id` so it is safe to use both as a lookup key and as a filename component.
pub fn normalize_user_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().to_lowercase();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("User ID must be between 1 and 64 characters".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '-'))
    {
        return Err("User ID contains invalid characters".to_string());
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_encrypted_auth_db_lifecycle() {
        let db_path = std::env::temp_dir().join("test_encrypted_auth.db");
        let _ = fs::remove_file(&db_path);

        // 1. Initialize encrypted auth.db with admin credentials
        let conn = init_auth_db(&db_path, "admin", "SuperSecretAdmin123!")
            .expect("Failed to initialize encrypted auth.db");

        // 2. Register a user and verify login derives the exact same SQLCipher key
        let reg_key = register_user(&conn, "Navjot@Example.com", "MyPortfolioPass99!")
            .expect("Registration failed");
        let (norm_id, login_key) =
            verify_login_and_derive_key(&conn, "navjot@example.com", "MyPortfolioPass99!")
                .expect("Login verification failed");

        assert_eq!(norm_id, "navjot@example.com");
        assert_eq!(reg_key, login_key);

        // 3. Wrong user password must fail
        assert!(verify_login_and_derive_key(&conn, "navjot@example.com", "WrongPass!").is_err());
        drop(conn);

        // 4. Opening auth.db with wrong admin credentials must fail SQLCipher decryption
        let bad_admin = init_auth_db(&db_path, "admin", "WrongAdminPassword");
        assert!(bad_admin.is_err(), "Opening SQLCipher DB with wrong admin password must fail");

        // 5. Re-opening with correct admin credentials succeeds
        let reopened = init_auth_db(&db_path, "admin", "SuperSecretAdmin123!")
            .expect("Re-opening with valid admin credentials failed");
        let (_, second_login_key) =
            verify_login_and_derive_key(&reopened, "navjot@example.com", "MyPortfolioPass99!")
                .expect("Login after reopen failed");
        assert_eq!(reg_key, second_login_key);

        let _ = fs::remove_file(&db_path);
    }
}
