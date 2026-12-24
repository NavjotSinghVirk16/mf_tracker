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

    ensure_user_profile_columns(&conn)?;

    Ok(conn)
}

/// Ensures existing `auth.db` tables have `display_name`, `email`, `role`, and `portfolio_key_hex`.
/// Also promotes the earliest registered user to `'admin'` if no admin exists yet.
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
    if !cols.iter().any(|c| c == "role") {
        conn.execute(
            "ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user';",
            [],
        )
        .map_err(|e| format!("Failed adding role column: {}", e))?;
    }
    if !cols.iter().any(|c| c == "portfolio_key_hex") {
        conn.execute(
            "ALTER TABLE users ADD COLUMN portfolio_key_hex TEXT NOT NULL DEFAULT '';",
            [],
        )
        .map_err(|e| format!("Failed adding portfolio_key_hex column: {}", e))?;
    }

    let total_users: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap_or(0);
    let admin_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
            r.get(0)
        })
        .unwrap_or(0);

    if total_users > 0 && admin_count == 0 {
        conn.execute(
            "UPDATE users SET role = 'admin' WHERE rowid = (SELECT MIN(rowid) FROM users)",
            [],
        )
        .map_err(|e| format!("Failed bootstrapping initial admin user: {}", e))?;
    }

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS portfolio_shares (
            owner_user_id TEXT NOT NULL, viewer_user_id TEXT NOT NULL,
            can_chart INTEGER NOT NULL DEFAULT 1, can_tax INTEGER NOT NULL DEFAULT 1,
            can_transactions INTEGER NOT NULL DEFAULT 1, can_export INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (owner_user_id, viewer_user_id)
        );
        CREATE TABLE IF NOT EXISTS share_requests (
            owner_user_id TEXT NOT NULL, requester_user_id TEXT NOT NULL,
            can_chart INTEGER NOT NULL DEFAULT 1, can_tax INTEGER NOT NULL DEFAULT 1,
            can_transactions INTEGER NOT NULL DEFAULT 1, can_export INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (owner_user_id, requester_user_id)
        );",
    )
    .map_err(|e| format!("Failed ensuring sharing tables: {}", e))?;

    let mut s_stmt = conn.prepare("PRAGMA table_info(portfolio_shares);").map_err(|e| e.to_string())?;
    let s_cols: Vec<String> = s_stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    for col in ["can_chart", "can_tax", "can_transactions", "can_export"] {
        if !s_cols.iter().any(|c| c == col) {
            let _ = conn.execute(&format!("ALTER TABLE portfolio_shares ADD COLUMN {col} INTEGER NOT NULL DEFAULT 1;"), []);
        }
    }

    Ok(())
}

/// Registers a new user in `auth.db`, assigns `'admin'` to the first registered user
/// (and `'user'` to subsequent users), stores the derived 64-hex SQLCipher key inside
/// encrypted `auth.db` (enabling zero-data-loss admin password resets via `PRAGMA rekey`),
/// and returns `(assigned_role, sqlcipher_hex_key)`.
pub fn register_user_with_details(
    conn: &Connection,
    user_id: &str,
    display_name: &str,
    email: &str,
    password: &str,
) -> Result<(String, String), String> {
    let clean_id = normalize_user_id(user_id)?;
    let name_clean = display_name.trim();
    let email_clean = email.trim();

    if name_clean.len() > 100 {
        return Err("Display name must be 100 characters or fewer".to_string());
    }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > 120) {
        return Err("Please enter a valid email address".to_string());
    }
    if password.len() < 8 {
        return Err("Password must be at least 8 characters long".to_string());
    }

    let existing_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .map_err(|e| format!("Failed checking existing user count: {}", e))?;
    let role = if existing_count == 0 { "admin" } else { "user" };

    let pw_salt = SaltString::generate(&mut OsRng);
    let password_hash = Argon2::default()
        .hash_password(password.as_bytes(), &pw_salt)
        .map_err(|e| format!("Password hashing failed: {}", e))?
        .to_string();

    let mut db_salt = [0u8; 16];
    OsRng.fill_bytes(&mut db_salt);
    let db_salt_hex = hex::encode(db_salt);

    let user_secret = format!("{}:{}", clean_id, password);
    let hex_key = derive_sqlcipher_hex_key(&user_secret, &db_salt)?;

    let rows = conn
        .execute(
            "INSERT OR IGNORE INTO users (user_id, display_name, email, role, password_hash, db_salt_hex, portfolio_key_hex)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                clean_id,
                name_clean,
                email_clean,
                role,
                password_hash,
                db_salt_hex,
                hex_key
            ],
        )
        .map_err(|e| format!("Database error registering user: {}", e))?;

    if rows == 0 {
        return Err(format!("User '{}' already exists", clean_id));
    }

    Ok((role.to_string(), hex_key))
}

#[allow(dead_code)]
pub fn register_user(conn: &Connection, user_id: &str, password: &str) -> Result<String, String> {
    let (_, hex_key) = register_user_with_details(conn, user_id, "", "", password)?;
    Ok(hex_key)
}

/// Verifies login credentials against `auth.db` and returns
/// `(normalized_user_id, role, sqlcipher_hex_key)`.
pub fn verify_login_and_derive_key(
    conn: &Connection,
    user_id: &str,
    password: &str,
) -> Result<(String, String, String), String> {
    let clean_id = normalize_user_id(user_id)?;

    let record: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT password_hash, db_salt_hex, role, portfolio_key_hex FROM users WHERE user_id = ?1",
            params![clean_id],

            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| format!("Auth query failed: {}", e))?;

    let (stored_hash, db_salt_hex, role, stored_port_key) =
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

    if stored_port_key.len() != 64 {
        let _ = conn.execute(
            "UPDATE users SET portfolio_key_hex = ?1 WHERE user_id = ?2",
            params![hex_key, clean_id],
        );
    }

    Ok((clean_id, role, hex_key))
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
    pub role: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Fetches the user's profile details from `auth.db`.
pub fn get_user_profile(conn: &Connection, user_id: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    conn.query_row(
        "SELECT user_id, display_name, email, role, created_at, updated_at FROM users WHERE user_id = ?1",
        params![clean_id],

        |r| {
            Ok(UserProfile {
                user_id: r.get(0)?,
                display_name: r.get(1)?,
                email: r.get(2)?,
                role: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        },
    )
    .map_err(|e| format!("Failed loading user profile: {}", e))
}

/// Lists all registered users in `auth.db` (for Admin User Management).
pub fn list_all_users(conn: &Connection) -> Result<Vec<UserProfile>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT user_id, display_name, email, role, created_at, updated_at
             FROM users
             ORDER BY CASE role WHEN 'admin' THEN 0 ELSE 1 END ASC, created_at ASC",
        )
        .map_err(|e| format!("Failed preparing user list query: {}", e))?;

    let rows = stmt
        .query_map([], |r| {
            Ok(UserProfile {
                user_id: r.get(0)?,
                display_name: r.get(1)?,
                email: r.get(2)?,
                role: r.get(3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })
        .map_err(|e| format!("Failed querying users: {}", e))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed reading user row: {}", e))
}

/// Updates a user's role (`admin` or `user`), preventing demotion of the final admin.
pub fn set_user_role(
    conn: &Connection,
    target_user_id: &str,
    new_role: &str,
) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(target_user_id)?;
    let role_clean = new_role.trim().to_lowercase();
    if role_clean != "admin" && role_clean != "user" {
        return Err("Role must be 'admin' or 'user'".to_string());
    }

    let current = get_user_profile(conn, &clean_id)?;
    if current.role == "admin" && role_clean == "user" {
        let admin_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        if admin_count <= 1 {
            return Err("Cannot demote the last remaining administrator".to_string());
        }
    }

    conn.execute(
        "UPDATE users SET role = ?1, updated_at = datetime('now') WHERE user_id = ?2",
        params![role_clean, clean_id],
    )
    .map_err(|e| format!("Failed updating user role: {}", e))?;

    get_user_profile(conn, &clean_id)
}

/// Deletes a user from `auth.db`, preventing deletion of the last admin.
pub fn delete_user_record(conn: &Connection, target_user_id: &str) -> Result<(), String> {
    let clean_id = normalize_user_id(target_user_id)?;
    let target = get_user_profile(conn, &clean_id)?;

    if target.role == "admin" {
        let admin_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        if admin_count <= 1 {
            return Err("Cannot delete the last remaining administrator".to_string());
        }
    }

    conn.execute("DELETE FROM users WHERE user_id = ?1", params![clean_id])
        .map_err(|e| format!("Failed deleting user from auth.db: {}", e))?;

    Ok(())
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

    // 4. Persist new password_hash, db_salt_hex & portfolio_key_hex in auth.db
    auth_conn
        .execute(
            "UPDATE users
             SET password_hash = ?1, db_salt_hex = ?2, portfolio_key_hex = ?3, updated_at = datetime('now')
             WHERE user_id = ?4",
            params![new_password_hash, new_db_salt_hex, new_hex_key, clean_id],
        )
        .map_err(|e| format!("Failed updating password in auth.db: {}", e))?;

    Ok(())
}

/// Admin password reset with zero data loss:
/// Reads `portfolio_key_hex` from `auth.db`, unlocks `portfolio_<user_id>.db`,
/// re-encrypts it via `PRAGMA rekey` using a new key derived from `new_password`,
/// and updates `password_hash`, `db_salt_hex`, and `portfolio_key_hex` in `auth.db`.
pub fn admin_reset_user_password_and_rekey<P: AsRef<Path>>(
    auth_conn: &Connection,
    portfolio_db_path: P,
    target_user_id: &str,
    new_password: &str,
) -> Result<bool, String> {
    let clean_id = normalize_user_id(target_user_id)?;
    if new_password.len() < 8 {
        return Err("New password must be at least 8 characters long".to_string());
    }

    let stored_port_key: String = auth_conn
        .query_row(
            "SELECT portfolio_key_hex FROM users WHERE user_id = ?1",
            params![clean_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| format!("Failed looking up target user: {}", e))?
        .ok_or_else(|| format!("User '{}' not found", clean_id))?;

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

    let mut rekeyed_existing = false;
    let db_path = portfolio_db_path.as_ref();

    if db_path.exists() {
        if stored_port_key.len() != 64 {
            return Err(
                "Target user has a legacy vault without a stored recovery key; user must log in once before admin rekey can preserve data"
                    .to_string(),
            );
        }
        let port_conn = open_encrypted_db(db_path, &stored_port_key)?;
        let rekey_sql = format!("PRAGMA rekey = \"x'{}'\";", new_hex_key);
        port_conn
            .execute_batch(&rekey_sql)
            .map_err(|e| format!("SQLCipher PRAGMA rekey failed during admin reset: {}", e))?;
        rekeyed_existing = true;
    }

    auth_conn
        .execute(
            "UPDATE users
             SET password_hash = ?1, db_salt_hex = ?2, portfolio_key_hex = ?3, updated_at = datetime('now')
             WHERE user_id = ?4",
            params![new_password_hash, new_db_salt_hex, new_hex_key, clean_id],
        )
        .map_err(|e| format!("Failed updating reset password in auth.db: {}", e))?;

    Ok(rekeyed_existing)
}

 
 
 
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShareScopes {
    #[serde(default = "default_true")]
    pub can_chart: bool,
    #[serde(default = "default_true")]
    pub can_tax: bool,
    #[serde(default = "default_true")]
    pub can_transactions: bool,
    #[serde(default = "default_true")]
    pub can_export: bool,
}
fn default_true() -> bool { true }
impl Default for ShareScopes {
    fn default() -> Self { Self { can_chart: true, can_tax: true, can_transactions: true, can_export: true } }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ShareGrantDto {
    pub user_id: String,
    pub display_name: String,
    pub scopes: ShareScopes,
    pub granted_at: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ShareCandidateDto {
    pub user_id: String,
    pub display_name: String,
}

fn map_share_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ShareGrantDto> {
    Ok(ShareGrantDto {
        user_id: r.get(0)?,
        display_name: r.get(1)?,
        scopes: ShareScopes {
            can_chart: r.get::<_, i64>(2)? != 0,
            can_tax: r.get::<_, i64>(3)? != 0,
            can_transactions: r.get::<_, i64>(4)? != 0,
            can_export: r.get::<_, i64>(5)? != 0,
        },
        granted_at: r.get(6)?,
    })
}

pub fn upsert_portfolio_share(conn: &Connection, owner_id: &str, viewer_id: &str, sc: ShareScopes) -> Result<(), String> {
    let owner = normalize_user_id(owner_id)?;
    let viewer = normalize_user_id(viewer_id)?;
    if owner == viewer { return Err("You already own your portfolio".to_string()); }
    let exists: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE user_id = ?1", params![viewer], |r| r.get(0)).unwrap_or(0);
    if exists == 0 { return Err(format!("User '@{}' does not exist", viewer)); }
    conn.execute(
        "INSERT INTO portfolio_shares (owner_user_id, viewer_user_id, can_chart, can_tax, can_transactions, can_export)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(owner_user_id, viewer_user_id) DO UPDATE SET
            can_chart = excluded.can_chart, can_tax = excluded.can_tax,
            can_transactions = excluded.can_transactions, can_export = excluded.can_export",
        params![owner, viewer, sc.can_chart as i64, sc.can_tax as i64, sc.can_transactions as i64, sc.can_export as i64],
    ).map_err(|e| format!("Failed saving share permissions: {e}"))?;
    let _ = conn.execute("DELETE FROM share_requests WHERE owner_user_id = ?1 AND requester_user_id = ?2", params![owner, viewer]);
    Ok(())
}

pub fn revoke_portfolio_share(conn: &Connection, owner_id: &str, viewer_id: &str) -> Result<(), String> {
    let owner = normalize_user_id(owner_id)?;
    let viewer = normalize_user_id(viewer_id)?;
    conn.execute("DELETE FROM portfolio_shares WHERE owner_user_id = ?1 AND viewer_user_id = ?2", params![owner, viewer])
        .map_err(|e| format!("Failed revoking share: {e}"))?;
    Ok(())
}

pub fn list_outgoing_shares(conn: &Connection, owner_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let owner = normalize_user_id(owner_id)?;
    let mut stmt = conn.prepare(
        "SELECT s.viewer_user_id, u.display_name, s.can_chart, s.can_tax, s.can_transactions, s.can_export, s.created_at
         FROM portfolio_shares s JOIN users u ON u.user_id = s.viewer_user_id WHERE s.owner_user_id = ?1 ORDER BY s.created_at DESC",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![owner], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn list_incoming_shares(conn: &Connection, viewer_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let viewer = normalize_user_id(viewer_id)?;
    let mut stmt = conn.prepare(
        "SELECT s.owner_user_id, u.display_name, s.can_chart, s.can_tax, s.can_transactions, s.can_export, s.created_at
         FROM portfolio_shares s JOIN users u ON u.user_id = s.owner_user_id WHERE s.viewer_user_id = ?1 ORDER BY u.user_id ASC",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![viewer], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn get_shared_portfolio_access(conn: &Connection, owner_id: &str, viewer_id: &str) -> Result<(String, ShareScopes), String> {
    let owner = normalize_user_id(owner_id)?;
    let viewer = normalize_user_id(viewer_id)?;
    let rec: Option<(String, ShareScopes)> = conn.query_row(
        "SELECT u.portfolio_key_hex, s.can_chart, s.can_tax, s.can_transactions, s.can_export
         FROM portfolio_shares s JOIN users u ON u.user_id = s.owner_user_id
         WHERE s.owner_user_id = ?1 AND s.viewer_user_id = ?2",
        params![owner, viewer],

        |r| Ok((r.get(0)?, ShareScopes {
            can_chart: r.get::<_, i64>(1)? != 0, can_tax: r.get::<_, i64>(2)? != 0,
            can_transactions: r.get::<_, i64>(3)? != 0, can_export: r.get::<_, i64>(4)? != 0,
        })),
    ).optional().map_err(|e| format!("Share lookup failed: {e}"))?;
    let (hex_key, scopes) = rec.ok_or_else(|| "Read-only access denied or revoked".to_string())?;
    if hex_key.len() != 64 { return Err("Owner vault has not initialized a shareable recovery key yet".to_string()); }
    Ok((hex_key, scopes))
}

pub fn search_users_for_sharing(conn: &Connection, caller_id: &str, query: &str, mode: &str) -> Result<Vec<ShareCandidateDto>, String> {
    let caller = normalize_user_id(caller_id)?;
    let q = query.trim().to_lowercase();
    let pattern = format!("%{}%", q);
    let sql = if mode == "request" {
        "SELECT u.user_id, u.display_name FROM users u WHERE u.user_id != ?1
         AND NOT EXISTS (SELECT 1 FROM portfolio_shares s WHERE s.owner_user_id = u.user_id AND s.viewer_user_id = ?1)
         AND NOT EXISTS (SELECT 1 FROM share_requests r WHERE r.owner_user_id = u.user_id AND r.requester_user_id = ?1)
         AND (?2 = '' OR LOWER(u.user_id) LIKE ?3 OR LOWER(u.display_name) LIKE ?3) ORDER BY u.user_id ASC LIMIT 10"
    } else {
        "SELECT u.user_id, u.display_name FROM users u WHERE u.user_id != ?1
         AND NOT EXISTS (SELECT 1 FROM portfolio_shares s WHERE s.owner_user_id = ?1 AND s.viewer_user_id = u.user_id)
         AND (?2 = '' OR LOWER(u.user_id) LIKE ?3 OR LOWER(u.display_name) LIKE ?3) ORDER BY u.user_id ASC LIMIT 10"
    };
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![caller, q, pattern], |r| {
        Ok(ShareCandidateDto { user_id: r.get(0)?, display_name: r.get(1)? })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn create_share_request(conn: &Connection, requester_id: &str, owner_id: &str, sc: ShareScopes) -> Result<(), String> {
    let req_id = normalize_user_id(requester_id)?;
    let own_id = normalize_user_id(owner_id)?;
    if req_id == own_id { return Err("You already own your portfolio".to_string()); }
    let exists: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE user_id = ?1", params![own_id], |r| r.get(0)).unwrap_or(0);
    if exists == 0 { return Err(format!("User '@{}' does not exist", own_id)); }
    let already: i64 = conn.query_row(
        "SELECT COUNT(*) FROM portfolio_shares WHERE owner_user_id = ?1 AND viewer_user_id = ?2", params![own_id, req_id], |r| r.get(0),
    ).unwrap_or(0);
    if already > 0 { return Err(format!("You already have access to '@{}'", own_id)); }
    conn.execute(
        "INSERT INTO share_requests (owner_user_id, requester_user_id, can_chart, can_tax, can_transactions, can_export)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(owner_user_id, requester_user_id) DO UPDATE SET
            can_chart = excluded.can_chart, can_tax = excluded.can_tax,
            can_transactions = excluded.can_transactions, can_export = excluded.can_export, created_at = datetime('now')",
        params![own_id, req_id, sc.can_chart as i64, sc.can_tax as i64, sc.can_transactions as i64, sc.can_export as i64],
    ).map_err(|e| format!("Failed submitting view request: {e}"))?;
    Ok(())
}

pub fn list_incoming_requests(conn: &Connection, owner_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let owner = normalize_user_id(owner_id)?;
    let mut stmt = conn.prepare(
        "SELECT r.requester_user_id, u.display_name, r.can_chart, r.can_tax, r.can_transactions, r.can_export, r.created_at
         FROM share_requests r JOIN users u ON u.user_id = r.requester_user_id WHERE r.owner_user_id = ?1 ORDER BY r.created_at DESC",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![owner], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn list_outgoing_requests(conn: &Connection, requester_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let req_id = normalize_user_id(requester_id)?;
    let mut stmt = conn.prepare(
        "SELECT r.owner_user_id, u.display_name, r.can_chart, r.can_tax, r.can_transactions, r.can_export, r.created_at
         FROM share_requests r JOIN users u ON u.user_id = r.owner_user_id WHERE r.requester_user_id = ?1 ORDER BY r.created_at DESC",
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![req_id], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn decline_or_cancel_request(conn: &Connection, owner_id: &str, requester_id: &str) -> Result<(), String> {
    let o = normalize_user_id(owner_id)?;
    let r = normalize_user_id(requester_id)?;
    conn.execute("DELETE FROM share_requests WHERE owner_user_id = ?1 AND requester_user_id = ?2", params![o, r])
        .map_err(|e| format!("Failed removing request: {e}"))?;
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
        let (norm_id, role, login_key) =
            verify_login_and_derive_key(&conn, "navjot@example.com", "MyPortfolioPass99!")
                .expect("Login verification failed");

        assert_eq!(norm_id, "navjot@example.com");
        assert_eq!(role, "admin");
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
        let (_, _, second_login_key) =
            verify_login_and_derive_key(&reopened, "navjot@example.com", "MyPortfolioPass99!")
                .expect("Login after reopen failed");
        assert_eq!(reg_key, second_login_key);

        let _ = fs::remove_file(&db_path);
    }

    #[test]
    fn test_portfolio_sharing_requests_scopes_and_revocation() {
        let db_path = std::env::temp_dir().join("test_auth_sharing.db");
        let _ = fs::remove_file(&db_path);
        let conn = init_auth_db(&db_path, "admin", "SuperSecretAdmin123!").unwrap();

        let (_, owner_key) = register_user_with_details(&conn, "alice", "Alice", "a@test.com", "AlicePass123!").unwrap();
        register_user_with_details(&conn, "bob", "Bob", "b@test.com", "BobPass123!").unwrap();

        assert!(get_shared_portfolio_access(&conn, "alice", "bob").is_err());
        assert_eq!(search_users_for_sharing(&conn, "bob", "ali", "request").unwrap().len(), 1);

        let req_scopes = ShareScopes { can_chart: true, can_tax: false, can_transactions: true, can_export: false };
        create_share_request(&conn, "bob", "alice", req_scopes).unwrap();
        assert_eq!(list_incoming_requests(&conn, "alice").unwrap().len(), 1);
        assert!(search_users_for_sharing(&conn, "bob", "ali", "request").unwrap().is_empty());

        upsert_portfolio_share(&conn, "alice", "bob", req_scopes).unwrap();
        assert!(list_incoming_requests(&conn, "alice").unwrap().is_empty());

        let (resolved_key, active_scopes) = get_shared_portfolio_access(&conn, "alice", "bob").unwrap();
        assert_eq!(resolved_key, owner_key);
        assert!(active_scopes.can_chart && active_scopes.can_transactions);
        assert!(!active_scopes.can_tax && !active_scopes.can_export);

        revoke_portfolio_share(&conn, "alice", "bob").unwrap();
        assert!(get_shared_portfolio_access(&conn, "alice", "bob").is_err());
        let _ = fs::remove_file(&db_path);
    }

    #[test]
    fn test_shared_vault_pragma_query_only_blocks_writes() {
        let port_p = std::env::temp_dir().join("test_ro_enforced.db");
        let _ = fs::remove_file(&port_p);
        let key = derive_sqlcipher_hex_key("alice:AlicePass123!", b"0123456789abcdef").unwrap();
        let conn = crate::repository::portfolio_repo::init_user_portfolio_db(&port_p, &key).unwrap();
        drop(conn);

        let mut ro_conn = open_encrypted_db(&port_p, &key).unwrap();
        ro_conn.execute_batch("PRAGMA query_only = ON;").unwrap();
        let write_res = crate::repository::portfolio_repo::create_manual_transaction(
            &mut ro_conn,
            &crate::repository::portfolio_repo::ManualTransactionInput {
                folio_no: "123".into(), amc_name: "AMC".into(), isin: "INF000000001".into(),
                fund_name: "Test".into(), category: "Equity".into(), tx_date: "2026-01-01".into(),
                tx_type: "Purchase".into(), description: "".into(),
                units: 10.0, nav: 10.0, gross_amount: 100.0, stamp_duty: 0.0, stt: 0.0,
            },
        );
        assert!(write_res.is_err(), "PRAGMA query_only = ON must reject writes");
        let _ = fs::remove_file(&port_p);
    }

    #[test]
    fn test_password_rekey_and_admin_guardrails() {
        let dir = std::env::temp_dir();
        let auth_p = dir.join("test_rekey_auth.db");
        let port_p = dir.join("test_rekey_port.db");
        let _ = fs::remove_file(&auth_p);
        let _ = fs::remove_file(&port_p);

        let aconn = init_auth_db(&auth_p, "admin", "RootSecret123!").unwrap();
        let (role1, key1) = register_user_with_details(&aconn, "owner1", "Owner", "o@t.com", "OldPass123!").unwrap();
        let (role2, _) = register_user_with_details(&aconn, "member2", "Member", "m@t.com", "MemPass123!").unwrap();
        assert_eq!(role1, "admin");
        assert_eq!(role2, "user");
        assert!(set_user_role(&aconn, "owner1", "user").is_err());
        assert!(delete_user_record(&aconn, "owner1").is_err());

        let pconn = crate::repository::portfolio_repo::init_user_portfolio_db(&port_p, &key1).unwrap();
        change_user_password_and_rekey(&aconn, &pconn, "owner1", "OldPass123!", "NewPass456!").unwrap();
        drop(pconn);

        let (_, _, key2) = verify_login_and_derive_key(&aconn, "owner1", "NewPass456!").unwrap();
        assert_ne!(key1, key2);
        assert!(open_encrypted_db(&port_p, &key1).is_err());
        assert!(open_encrypted_db(&port_p, &key2).is_ok());

        assert!(admin_reset_user_password_and_rekey(&aconn, &port_p, "owner1", "AdminReset789!").unwrap());
        let (_, _, key3) = verify_login_and_derive_key(&aconn, "owner1", "AdminReset789!").unwrap();
        assert!(open_encrypted_db(&port_p, &key3).is_ok());
        let _ = fs::remove_file(&auth_p);
        let _ = fs::remove_file(&port_p);
    }
}
