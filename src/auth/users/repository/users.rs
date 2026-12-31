use rusqlite::{Connection, params};

#[derive(Debug, Clone, serde::Serialize)]
pub struct UserProfile {
    pub user_id: String, pub display_name: String, pub email: String,
    pub role: String, pub live_updates_enabled: bool, pub hitl_reversal_level: String,
    pub created_at: String, pub updated_at: String,
}

pub fn normalize_hitl_level(raw: &str) -> Result<String, String> {
    let v = raw.trim().to_ascii_lowercase();
    if matches!(v.as_str(), "always" | "high" | "medium" | "low") {
        Ok(v)
    } else {
        Err("hitl_reversal_level must be one of: always, high, medium, low".into())
    }
}

pub fn normalize_user_id(raw: &str) -> Result<String, String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let trimmed = raw.trim().to_lowercase();
    if trimmed.is_empty() || trimmed.len() > cfg.max_user_id_length {
        return Err(format!("User ID must be between 1 and {} characters", cfg.max_user_id_length));
    }
    if !trimmed.chars().all(|c| c.is_ascii_alphanumeric() || cfg.allowed_user_id_symbols.contains(c)) {
        return Err("User ID contains invalid characters".into());
    }
    Ok(trimmed)
}

pub fn ensure_user_profile_columns(conn: &Connection) -> Result<(), String> {
    let mut stmt = conn.prepare("PRAGMA table_info(users);").map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    for (col, ddl) in [
        ("display_name", "ALTER TABLE users ADD COLUMN display_name TEXT NOT NULL DEFAULT '';"),
        ("email", "ALTER TABLE users ADD COLUMN email TEXT NOT NULL DEFAULT '';"),
        ("role", "ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user';"),
        ("portfolio_key_hex", "ALTER TABLE users ADD COLUMN portfolio_key_hex TEXT NOT NULL DEFAULT '';"),
        ("live_updates_enabled", "ALTER TABLE users ADD COLUMN live_updates_enabled INTEGER NOT NULL DEFAULT 1;"),
        ("hitl_reversal_level", "ALTER TABLE users ADD COLUMN hitl_reversal_level TEXT NOT NULL DEFAULT 'always';"),
    ] {
        if !cols.iter().any(|c| c == col) { conn.execute(ddl, []).map_err(|e| format!("Failed adding {col}: {e}"))?; }
    }
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap_or(0);
    let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).unwrap_or(0);
    if total > 0 && admins == 0 { let _ = conn.execute("UPDATE users SET role = 'admin' WHERE rowid = (SELECT MIN(rowid) FROM users)", []); }
    crate::auth::sharing::ensure_sharing_tables(conn)
}

pub fn get_user_profile(conn: &Connection, user_id: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    conn.query_row("SELECT user_id, display_name, email, role, live_updates_enabled, hitl_reversal_level, created_at, updated_at FROM users WHERE user_id = ?1", params![clean_id], |r| {
        Ok(UserProfile { user_id: r.get(0)?, display_name: r.get(1)?, email: r.get(2)?, role: r.get(3)?, live_updates_enabled: r.get::<_, i64>(4)? != 0, hitl_reversal_level: r.get(5)?, created_at: r.get(6)?, updated_at: r.get(7)? })
    }).map_err(|e| format!("Failed loading user profile: {e}"))
}

pub fn update_user_profile(conn: &Connection, user_id: &str, display_name: &str, email: &str, live_updates: Option<bool>, hitl_level: Option<&str>) -> Result<UserProfile, String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let clean_id = normalize_user_id(user_id)?;
    let (name_clean, email_clean) = (display_name.trim(), email.trim());
    if name_clean.len() > cfg.max_display_name_length { return Err(format!("Display name must be {} characters or fewer", cfg.max_display_name_length)); }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > cfg.max_email_length) { return Err("Please enter a valid email address".into()); }
    let norm_hitl = match hitl_level { Some(v) => Some(normalize_hitl_level(v)?), None => None };
    conn.execute("UPDATE users SET display_name = ?1, email = ?2, live_updates_enabled = COALESCE(?3, live_updates_enabled), hitl_reversal_level = COALESCE(?4, hitl_reversal_level), updated_at = datetime('now') WHERE user_id = ?5", params![name_clean, email_clean, live_updates.map(|b| b as i64), norm_hitl, clean_id]).map_err(|e| e.to_string())?;
    get_user_profile(conn, &clean_id)
}
