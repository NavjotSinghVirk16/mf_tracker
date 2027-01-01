use rusqlite::{Connection, params};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AiFeaturePrefs {
    pub isin_disambiguation: bool,
    pub tx_reversal_review: bool,
    pub tax_harvest_insights: bool,
}

impl Default for AiFeaturePrefs {
    fn default() -> Self {
        Self { isin_disambiguation: true, tx_reversal_review: false, tax_harvest_insights: false }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UserProfile {
    pub user_id: String, pub display_name: String, pub email: String,
    pub role: String, pub live_updates_enabled: bool, pub hitl_reversal_level: String,
    pub preferred_timezone: String,
    pub has_gemini_api_key: bool, pub ai_features: AiFeaturePrefs,
    pub created_at: String, pub updated_at: String,
}

pub fn normalize_preferred_timezone(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") || t.eq_ignore_ascii_case("local") {
        return Ok(String::new());
    }
    t.parse::<chrono_tz::Tz>()
        .map(|tz| tz.name().to_string())
        .map_err(|_| format!("Invalid IANA timezone '{t}'"))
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
        ("preferred_timezone", "ALTER TABLE users ADD COLUMN preferred_timezone TEXT NOT NULL DEFAULT '';"),
        ("gemini_api_key", "ALTER TABLE users ADD COLUMN gemini_api_key TEXT NOT NULL DEFAULT '';"),
        ("ai_features_json", "ALTER TABLE users ADD COLUMN ai_features_json TEXT NOT NULL DEFAULT '{}';"),
    ] {
        if !cols.iter().any(|c| c == col) { conn.execute(ddl, []).map_err(|e| format!("Failed adding {col}: {e}"))?; }
    }
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap_or(0);
    let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).unwrap_or(0);
    if total > 0 && admins == 0 { let _ = conn.execute("UPDATE users SET role = 'admin' WHERE rowid = (SELECT MIN(rowid) FROM users)", []); }
    crate::auth::sharing::ensure_sharing_tables(conn)
}

pub fn get_user_gemini_api_key(conn: &Connection, user_id: &str) -> Option<String> {
    let clean_id = normalize_user_id(user_id).ok()?;
    conn.query_row("SELECT gemini_api_key FROM users WHERE user_id = ?1", params![clean_id], |r| r.get::<_, String>(0))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn get_user_profile(conn: &Connection, user_id: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    conn.query_row("SELECT user_id, display_name, email, role, live_updates_enabled, hitl_reversal_level, preferred_timezone, gemini_api_key, ai_features_json, created_at, updated_at FROM users WHERE user_id = ?1", params![clean_id], |r| {
        let raw_key: String = r.get(7)?;
        let raw_ai: String = r.get(8)?;
        let raw_ca: String = r.get(9)?;
        let raw_ua: String = r.get(10)?;
        let ai_features: AiFeaturePrefs = serde_json::from_str(&raw_ai).unwrap_or_default();
        Ok(UserProfile { user_id: r.get(0)?, display_name: r.get(1)?, email: r.get(2)?, role: r.get(3)?, live_updates_enabled: r.get::<_, i64>(4)? != 0, hitl_reversal_level: r.get(5)?, preferred_timezone: r.get(6)?, has_gemini_api_key: !raw_key.trim().is_empty(), ai_features, created_at: crate::utils::utc_db_to_iso(&raw_ca), updated_at: crate::utils::utc_db_to_iso(&raw_ua) })
    }).map_err(|e| format!("Failed loading user profile: {e}"))
}

pub fn update_user_profile(conn: &Connection, user_id: &str, display_name: &str, email: &str, live_updates: Option<bool>, hitl_level: Option<&str>, preferred_tz: Option<&str>, new_gemini_key: Option<&str>, clear_gemini_key: bool, ai_features: Option<&AiFeaturePrefs>) -> Result<UserProfile, String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let clean_id = normalize_user_id(user_id)?;
    let (name_clean, email_clean) = (display_name.trim(), email.trim());
    if name_clean.len() > cfg.max_display_name_length { return Err(format!("Display name must be {} characters or fewer", cfg.max_display_name_length)); }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > cfg.max_email_length) { return Err("Please enter a valid email address".into()); }
    let norm_hitl = match hitl_level { Some(v) => Some(normalize_hitl_level(v)?), None => None };
    let norm_tz = match preferred_tz { Some(v) => Some(normalize_preferred_timezone(v)?), None => None };
    let key_patch: Option<String> = if clear_gemini_key { Some(String::new()) } else { new_gemini_key.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string) };
    let ai_json_patch: Option<String> = ai_features.and_then(|f| serde_json::to_string(f).ok());
    conn.execute("UPDATE users SET display_name = ?1, email = ?2, live_updates_enabled = COALESCE(?3, live_updates_enabled), hitl_reversal_level = COALESCE(?4, hitl_reversal_level), preferred_timezone = COALESCE(?5, preferred_timezone), gemini_api_key = COALESCE(?6, gemini_api_key), ai_features_json = COALESCE(?7, ai_features_json), updated_at = datetime('now') WHERE user_id = ?8", params![name_clean, email_clean, live_updates.map(|b| b as i64), norm_hitl, norm_tz, key_patch, ai_json_patch, clean_id]).map_err(|e| e.to_string())?;
    get_user_profile(conn, &clean_id)
}
