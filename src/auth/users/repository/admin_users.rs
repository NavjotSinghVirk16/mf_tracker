use crate::auth::crypto::{derive_sqlcipher_hex_key, open_encrypted_db};
use super::users::{UserProfile, get_user_profile, normalize_user_id};
use argon2::{Argon2, password_hash::{PasswordHasher, SaltString, rand_core::OsRng}};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::path::Path;

pub fn list_all_users(conn: &Connection) -> Result<Vec<UserProfile>, String> {
    let mut stmt = conn.prepare("SELECT user_id, display_name, email, role, live_updates_enabled, hitl_reversal_level, short_horizon_return_mode, zoom_return_mode, preferred_timezone, gemini_api_key, ai_features_json, zero_knowledge_mode, allow_daily_cas_requests, must_change_password, password_changed_at, created_at, updated_at, sec_112a_buffer FROM users ORDER BY CASE role WHEN 'admin' THEN 0 ELSE 1 END ASC, created_at ASC").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| {
        let rk: String = r.get(9)?;
        let ra: String = r.get(10)?;
        let zk_mode: bool = r.get::<_, i64>(11)? != 0;
        let allow_daily: bool = r.get::<_, i64>(12)? != 0;
        let forced: bool = r.get::<_, i64>(13)? != 0;
        let pw_at: String = r.get(14)?;
        let ca: String = r.get(15)?;
        let ua: String = r.get(16)?;
        let buf_val: f64 = r.get::<_, f64>(17).unwrap_or(0.0).max(0.0);
        let (must_change, reason) = super::users::compute_password_change_requirement(forced, &pw_at);
        Ok(UserProfile { user_id: r.get(0)?, display_name: r.get(1)?, email: r.get(2)?, role: r.get(3)?, live_updates_enabled: r.get::<_, i64>(4)? != 0, hitl_reversal_level: r.get(5)?, short_horizon_return_mode: r.get(6)?, zoom_return_mode: r.get(7)?, sec_112a_buffer: buf_val, preferred_timezone: r.get(8)?, has_gemini_api_key: !rk.trim().is_empty(), ai_features: serde_json::from_str(&ra).unwrap_or_default(), zero_knowledge_mode: zk_mode, allow_daily_cas_requests: allow_daily, must_change_password: must_change, password_change_reason: reason, created_at: crate::utils::utc_db_to_iso(&ca), updated_at: crate::utils::utc_db_to_iso(&ua) })
    }).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn set_user_daily_cas_privilege(conn: &Connection, target_id: &str, allow: bool) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(target_id)?;
    let updated = conn.execute("UPDATE users SET allow_daily_cas_requests = ?1, updated_at = datetime('now') WHERE user_id = ?2", params![allow as i64, clean_id]).map_err(|e| e.to_string())?;
    if updated == 0 { return Err(format!("User '{clean_id}' not found")); }
    get_user_profile(conn, &clean_id)
}

pub fn set_user_role(conn: &Connection, target_id: &str, new_role: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(target_id)?;
    let role_clean = new_role.trim().to_lowercase();
    if role_clean != "admin" && role_clean != "user" { return Err("Role must be 'admin' or 'user'".into()); }
    if get_user_profile(conn, &clean_id)?.role == "admin" && role_clean == "user" {
        let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).unwrap_or(0);
        if admins <= 1 { return Err("Cannot demote the last remaining administrator".into()); }
    }
    conn.execute("UPDATE users SET role = ?1, updated_at = datetime('now') WHERE user_id = ?2", params![role_clean, clean_id]).map_err(|e| e.to_string())?;
    get_user_profile(conn, &clean_id)
}
pub fn delete_user_record(conn: &Connection, target_id: &str) -> Result<(), String> {
    let clean_id = normalize_user_id(target_id)?;
    if get_user_profile(conn, &clean_id)?.role == "admin" {
        let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).unwrap_or(0);
        if admins <= 1 { return Err("Cannot delete the last remaining administrator".into()); }
    }
    conn.execute("DELETE FROM users WHERE user_id = ?1", params![clean_id]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn admin_reset_user_password_and_rekey<P: AsRef<Path>>(auth_conn: &mut Connection, port_db_path: P, target_id: &str, new_pw: &str) -> Result<bool, String> {
    let clean_id = normalize_user_id(target_id)?;
    let (stored_key, zk_mode): (String, bool) = auth_conn.query_row("SELECT portfolio_key_hex, zero_knowledge_mode FROM users WHERE user_id = ?1", params![clean_id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))).optional().map_err(|e| e.to_string())?.ok_or_else(|| format!("User '{clean_id}' not found"))?;
    super::credentials::validate_password_policy(new_pw)?;
    let pw_hash = Argon2::default().hash_password(new_pw.as_bytes(), &SaltString::generate(&mut OsRng)).map_err(|e| e.to_string())?.to_string();
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let new_key = derive_sqlcipher_hex_key(&format!("{clean_id}:{new_pw}"), &salt)?;
    let stored_new_key = if zk_mode { String::new() } else { new_key.clone() };
    let tx = auth_conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    super::credentials::check_and_record_password_history(&tx, &clean_id, new_pw, &pw_hash)?;
    let updated = tx.execute("UPDATE users SET password_hash=?1, db_salt_hex=?2, portfolio_key_hex=?3, must_change_password=1, updated_at=datetime('now') WHERE user_id=?4", params![pw_hash, hex::encode(salt), stored_new_key, clean_id]).map_err(|e| e.to_string())?;
    if updated == 0 { return Err(format!("User '{clean_id}' not found")); }
    let mut rekeyed = false;
    if port_db_path.as_ref().exists() {
        if zk_mode { return Err("User enabled Strict Zero-Knowledge mode; admin cannot unlock or rekey their vault without their old password.".into()); }
        if stored_key.len() != 64 { return Err("Legacy vault without recovery key; user must log in once first".into()); }
        let pconn = open_encrypted_db(port_db_path, &stored_key)?;
        pconn.execute_batch(&format!("PRAGMA rekey = \"x'{new_key}'\";")).map_err(|e| format!("PRAGMA rekey failed: {e}"))?;
        rekeyed = true;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(rekeyed)
}
