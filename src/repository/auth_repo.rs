use std::path::Path;

use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, params};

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

    let conn =
        Connection::open(db_path).map_err(|e| format!("Failed to open SQLite file: {}", e))?;

    // `PRAGMA key` MUST be the very first statement executed on an encrypted connection
    let pragma_key = format!("PRAGMA key = \"x'{}'\";", hex_key);
    conn.execute_batch(&pragma_key)
        .map_err(|e| format!("Failed applying SQLCipher PRAGMA key: {}", e))?;

    // Force SQLCipher to read/initialize page 1 so wrong keys fail immediately here
    conn.query_row("SELECT count(*) FROM sqlite_master;", [], |r| {
        r.get::<_, i64>(0)
    })
    .map_err(|e| {
        format!(
            "SQLCipher unlock failed (wrong credentials or corrupted DB): {}",
            e
        )
    })?;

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

    // Migrates existing `auth.db` files by adding `display_name` and `email` if missing
    ensure_user_profile_columns(&conn)?;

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

#[derive(Debug, Clone, serde::Serialize)]
pub struct UserProfile {
    pub user_id: String,
    pub display_name: String,
    pub email: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Ensures existing `auth.db` tables have `display_name` and `email` columns.
pub fn ensure_user_profile_columns(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(users);")
        .map_err(|e| format!("Failed inspecting users table: {}", e))?;

    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| format!("Failed reading users columns: {}", e))?
        .filter_map(Result::ok)
        .collect();

    if !cols.iter().any(|c| c == "display_name") {
        conn.execute(
            "ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';",
            [],
        )
        .map_err(|e| format!("Failed adding display_name column: {}", e))?;
    }
    if !cols.iter().any(|c| c == "email") {
        conn.execute(
            "ALTER TABLE users ADD COLUMN email TEXT NOT NULL DEFAULT '';",
            [],
        )
        .map_err(|e| format!("Failed adding email column: {}", e))?;
    }
    Ok(())
}

/// Call `ensure_user_profile_columns(&conn)?;` right after applying `002_auth_schema.sql`
/// inside `init_auth_db(...)`.

/// Fetches the user's profile details from `auth.db`.
pub fn get_user_profile(conn: &Connection, user_id: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    conn.query_row(
        "SELECT user_id, display_name, email, created_at, updated_at FROM users WHERE user_id = ?1",
        params![clean_id],
        |r| {
            Ok(UserProfile {
                user_id: r.get(0)?,
                display_name: r.get(1)?,
                email: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
            })
        },
    )
    .map_err(|e| format!("Failed loading user profile: {}", e))
}

/// Updates `display_name` and `email` in `auth.db`.
pub fn update_user_profile(
    conn: &Connection,
    user_id: &str,
    display_name: &str,
    email: &str,
) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    let name_clean = display_name.trim();
    let email_clean = email.trim();

    if name_clean.len() > 100 {
        return Err("Display name must be 100 characters or fewer".to_string());
    }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > 120) {
        return Err("Please enter a valid email address".to_string());
    }

    conn.execute(
        "UPDATE users SET display_name = ?1, email = ?2, updated_at = datetime('now') WHERE user_id = ?3",
        params![name_clean, email_clean, clean_id],
    )
    .map_err(|e| format!("Failed updating user profile: {}", e))?;

    get_user_profile(conn, &clean_id)
}

/// Verifies `current_password`, generates a fresh random `db_salt_hex`, derives the new
/// 256-bit SQLCipher key, re-encrypts the active `portfolio_<user_id>.db` in-place via
/// `PRAGMA rekey`, and updates `auth.db` with the new password hash and salt.
pub fn change_user_password_and_rekey(
    auth_conn: &Connection,
    portfolio_conn: &Connection,
    user_id: &str,
    current_password: &str,
    new_password: &str,
) -> Result<(), String> {
    let clean_id = normalize_user_id(user_id)?;
    if new_password.len() < 8 {
        return Err("New password must be at least 8 characters long".to_string());
    }
    if current_password == new_password {
        return Err("New password must be different from your current password".to_string());
    }

    // 1. Verify current password against auth.db
    verify_login_and_derive_key(auth_conn, &clean_id, current_password)?;

    // 2. Hash new login password & generate fresh SQLCipher DB salt
    let pw_salt = SaltString::generate(&mut OsRng);
    let new_password_hash = Argon2::default()
        .hash_password(new_password.as_bytes(), &pw_salt)
        .map_err(|e| format!("Password hashing failed: {}", e))?
        .to_string();

    let mut new_db_salt = [0u8; 16];
    OsRng.fill_bytes(&mut new_db_salt);
    let new_db_salt_hex = hex::encode(new_db_salt);

    let new_secret = format!("{}:{}", clean_id, new_password);
    let new_hex_key = derive_sqlcipher_hex_key(&new_secret, &new_db_salt)?;

    // 3. Re-encrypt the user's SQLCipher portfolio database in-place FIRST
    let rekey_sql = format!("PRAGMA rekey = \"x'{}'\";", new_hex_key);
    portfolio_conn
        .execute_batch(&rekey_sql)
        .map_err(|e| format!("SQLCipher PRAGMA rekey failed: {}", e))?;

    // 4. Persist new password_hash & db_salt_hex in auth.db
    auth_conn
        .execute(
            "UPDATE users SET password_hash = ?1, db_salt_hex = ?2, updated_at = datetime('now') WHERE user_id = ?3",
            params![new_password_hash, new_db_salt_hex, clean_id],
        )
        .map_err(|e| format!("Failed updating password in auth.db: {}", e))?;

    Ok(())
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
        assert!(
            bad_admin.is_err(),
            "Opening SQLCipher DB with wrong admin password must fail"
        );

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
