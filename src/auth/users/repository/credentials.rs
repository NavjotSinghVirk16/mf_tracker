use crate::auth::crypto::derive_sqlcipher_hex_key;
use super::users::normalize_user_id;
use argon2::{Argon2, password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng}};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

pub fn register_user_with_details(conn: &Connection, user_id: &str, display_name: &str, email: &str, password: &str) -> Result<(String, String), String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let clean_id = normalize_user_id(user_id)?;
    let (name_clean, email_clean) = (display_name.trim(), email.trim());
    if name_clean.len() > cfg.max_display_name_length { return Err(format!("Display name must be {} characters or fewer", cfg.max_display_name_length)); }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > cfg.max_email_length) {
        return Err("Please enter a valid email address".into());
    }
    let min_len = cfg.min_password_length;
    if password.len() < min_len { return Err(format!("Password must be at least {min_len} characters long")); }
    let existing: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if existing > 0 && !cfg.allow_registration {
        return Err("New user registration is disabled by the server administrator.".into());
    }
    let role = if existing == 0 { "admin" } else { "user" };
    let pw_hash = Argon2::default().hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng)).map_err(|e| e.to_string())?.to_string();
    let mut db_salt = [0u8; 16];
    OsRng.fill_bytes(&mut db_salt);
    let hex_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{password}"), &db_salt)?;
    let rows = conn.execute(
        "INSERT OR IGNORE INTO users (user_id, display_name, email, role, password_hash, db_salt_hex, portfolio_key_hex) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![clean_id, name_clean, email_clean, role, pw_hash, hex::encode(db_salt), hex_key],
    ).map_err(|e| format!("Database error registering user: {e}"))?;
    if rows == 0 { return Err(format!("User '{clean_id}' already exists")); }
    Ok((role.to_string(), hex_key))
}
pub fn verify_login_and_derive_key(conn: &Connection, user_id: &str, password: &str) -> Result<(String, String, String), String> {
    let clean_id = normalize_user_id(user_id)?;
    let rec: Option<(String, String, String, String)> = conn
        .query_row("SELECT password_hash, db_salt_hex, role, portfolio_key_hex FROM users WHERE user_id = ?1", params![clean_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional().map_err(|e| e.to_string())?;
    let (stored_hash, salt_hex, role, stored_key) = rec.ok_or_else(|| "Invalid user ID or password".to_string())?;
    let parsed = PasswordHash::new(&stored_hash).map_err(|e| e.to_string())?;
    Argon2::default().verify_password(password.as_bytes(), &parsed).map_err(|_| "Invalid user ID or password".to_string())?;
    let hex_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{password}"), &hex::decode(&salt_hex).map_err(|e| e.to_string())?)?;
    if stored_key.len() != 64 {
        let _ = conn.execute("UPDATE users SET portfolio_key_hex = ?1 WHERE user_id = ?2", params![hex_key, clean_id]);
    }
    Ok((clean_id, role, hex_key))
}

pub fn change_user_password_and_rekey(auth_conn: &mut Connection, port_conn: &Connection, user_id: &str, current_pw: &str, new_pw: &str) -> Result<(), String> {
    let clean_id = normalize_user_id(user_id)?;
    let min_len = crate::auth::config::AuthModuleConfig::load().min_password_length;
    if new_pw.len() < min_len { return Err(format!("New password must be at least {min_len} characters long")); }
    if current_pw == new_pw { return Err("New password must be different from your current password".into()); }
    verify_login_and_derive_key(auth_conn, &clean_id, current_pw)?;
    let pw_hash = Argon2::default().hash_password(new_pw.as_bytes(), &SaltString::generate(&mut OsRng)).map_err(|e| e.to_string())?.to_string();
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let new_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{new_pw}"), &salt)?;
    let tx = auth_conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let updated = tx.execute("UPDATE users SET password_hash=?1, db_salt_hex=?2, portfolio_key_hex=?3, updated_at=datetime('now') WHERE user_id=?4", params![pw_hash, hex::encode(salt), new_key, clean_id]).map_err(|e| e.to_string())?;
    if updated == 0 { return Err(format!("User '{clean_id}' not found")); }
    port_conn.execute_batch(&format!("PRAGMA rekey = \"x'{new_key}'\";")).map_err(|e| format!("PRAGMA rekey failed: {e}"))?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}
