use crate::auth::crypto::derive_sqlcipher_hex_key;
use super::users::normalize_user_id;
use argon2::{Argon2, password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng}};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

pub fn validate_password_policy(password: &str) -> Result<(), String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let min_len = cfg.min_password_length.max(6);
    if password.len() < min_len { return Err(format!("Password must be at least {min_len} characters long")); }
    if !cfg.require_password_complexity { return Ok(()); }
    if !password.chars().any(|c| c.is_ascii_uppercase()) || !password.chars().any(|c| c.is_ascii_lowercase())
        || !password.chars().any(|c| c.is_ascii_digit()) || !password.chars().any(|c| !c.is_ascii_alphanumeric()) {
        return Err("Password must include uppercase, lowercase, number, and special symbol".into());
    }
    Ok(())
}

pub fn check_and_record_password_history(tx: &rusqlite::Transaction<'_>, user_id: &str, new_pw: &str, new_hash: &str) -> Result<(), String> {
    let keep = crate::auth::config::AuthModuleConfig::load().password_history_count;
    if keep > 0 {
        let mut st = tx.prepare("SELECT password_hash FROM user_password_history WHERE user_id = ?1 ORDER BY id DESC LIMIT ?2").map_err(|e| e.to_string())?;
        let old_hashes: Vec<String> = st.query_map(params![user_id, keep as i64], |r| r.get(0)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        for h in old_hashes {
            if let Ok(parsed) = PasswordHash::new(&h) && Argon2::default().verify_password(new_pw.as_bytes(), &parsed).is_ok() {
                return Err(format!("New password must not match any of your last {keep} passwords"));
            }
        }
    }
    tx.execute("INSERT INTO user_password_history (user_id, password_hash, created_at) VALUES (?1, ?2, datetime('now'))", params![user_id, new_hash]).map_err(|e| e.to_string())?;
    let prune_keep = keep.max(1) as i64;
    let _ = tx.execute("DELETE FROM user_password_history WHERE user_id = ?1 AND id NOT IN (SELECT id FROM user_password_history WHERE user_id = ?1 ORDER BY id DESC LIMIT ?2)", params![user_id, prune_keep]);
    Ok(())
}

pub fn register_user_with_details(conn: &Connection, user_id: &str, display_name: &str, email: &str, password: &str) -> Result<(String, String), String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let clean_id = normalize_user_id(user_id)?;
    let (name_clean, email_clean) = (display_name.trim(), email.trim());
    if name_clean.len() > cfg.max_display_name_length { return Err(format!("Display name must be {} characters or fewer", cfg.max_display_name_length)); }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > cfg.max_email_length) {
        return Err("Please enter a valid email address".into());
    }
    validate_password_policy(password)?;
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
        "INSERT OR IGNORE INTO users (user_id, display_name, email, role, password_hash, db_salt_hex, portfolio_key_hex, must_change_password, password_changed_at) VALUES (?1,?2,?3,?4,?5,?6,?7,0,datetime('now'))",
        params![clean_id, name_clean, email_clean, role, pw_hash, hex::encode(db_salt), hex_key],
    ).map_err(|e| format!("Database error registering user: {e}"))?;
    if rows == 0 { return Err(format!("User '{clean_id}' already exists")); }
    let _ = conn.execute("INSERT OR IGNORE INTO user_preferences (user_id) VALUES (?1)", params![clean_id]);
    let _ = conn.execute("INSERT INTO user_password_history (user_id, password_hash, created_at) VALUES (?1, ?2, datetime('now'))", params![clean_id, pw_hash]);
    Ok((role.to_string(), hex_key))
}
pub fn verify_login_and_derive_key(conn: &Connection, user_id: &str, password: &str) -> Result<(String, String, String), String> {
    let clean_id = normalize_user_id(user_id)?;
    let rec: Option<(String, String, String, String, bool)> = conn
        .query_row("SELECT password_hash, db_salt_hex, role, portfolio_key_hex, zero_knowledge_mode FROM users WHERE user_id = ?1", params![clean_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0)))
        .optional().map_err(|e| e.to_string())?;
    let Some((stored_hash, salt_hex, role, stored_key, zk_mode)) = rec else {
        tracing::warn!(user_id = %clean_id, "Login failed: user_id not found in auth.db");
        return Err("Invalid user ID or password".to_string());
    };
    let parsed = PasswordHash::new(&stored_hash).map_err(|e| e.to_string())?;
    if Argon2::default().verify_password(password.as_bytes(), &parsed).is_err() {
        tracing::warn!(user_id = %clean_id, "Login failed: password hash verification mismatch");
        return Err("Invalid user ID or password".to_string());
    }
    let hex_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{password}"), &hex::decode(&salt_hex).map_err(|e| e.to_string())?)?;
    if !zk_mode && stored_key.len() != 64 {
        let _ = conn.execute("UPDATE users SET portfolio_key_hex = ?1 WHERE user_id = ?2", params![hex_key, clean_id]);
    }
    Ok((clean_id, role, hex_key))
}

pub fn change_user_password_and_rekey(auth_conn: &mut Connection, port_conn: &Connection, user_id: &str, current_pw: &str, new_pw: &str) -> Result<(), String> {
    let clean_id = normalize_user_id(user_id)?;
    validate_password_policy(new_pw)?;
    if current_pw == new_pw { return Err("New password must be different from your current password".into()); }
    verify_login_and_derive_key(auth_conn, &clean_id, current_pw)?;
    let zk_mode: bool = auth_conn.query_row("SELECT zero_knowledge_mode FROM users WHERE user_id = ?1", params![clean_id], |r| Ok(r.get::<_, i64>(0)? != 0)).unwrap_or(false);
    let pw_hash = Argon2::default().hash_password(new_pw.as_bytes(), &SaltString::generate(&mut OsRng)).map_err(|e| e.to_string())?.to_string();
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let new_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{new_pw}"), &salt)?;
    let stored_new_key = if zk_mode { String::new() } else { new_key.clone() };
    let tx = auth_conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    check_and_record_password_history(&tx, &clean_id, new_pw, &pw_hash)?;
    let updated = tx.execute("UPDATE users SET password_hash=?1, db_salt_hex=?2, portfolio_key_hex=?3, must_change_password=0, password_changed_at=datetime('now'), updated_at=datetime('now') WHERE user_id=?4", params![pw_hash, hex::encode(salt), stored_new_key, clean_id]).map_err(|e| e.to_string())?;
    if updated == 0 { return Err(format!("User '{clean_id}' not found")); }
    port_conn.execute_batch(&format!("PRAGMA rekey = \"x'{new_key}'\";")).map_err(|e| format!("PRAGMA rekey failed: {e}"))?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}
