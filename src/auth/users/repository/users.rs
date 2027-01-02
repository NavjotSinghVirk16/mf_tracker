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
    pub short_horizon_return_mode: String, pub zoom_return_mode: String,
    pub sec_112a_buffer: f64, pub preferred_timezone: String,
    pub has_gemini_api_key: bool, pub ai_features: AiFeaturePrefs,
    pub zero_knowledge_mode: bool, pub allow_daily_cas_requests: bool,
    pub must_change_password: bool, pub password_change_reason: String,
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

pub fn normalize_return_mode(raw: &str) -> Result<String, String> {
    let v = raw.trim().to_ascii_lowercase();
    if matches!(v.as_str(), "simple_under_1y" | "simple_under_30d" | "always_xirr") {
        Ok(v)
    } else {
        Err("short_horizon_return_mode must be simple_under_1y, simple_under_30d, or always_xirr".into())
    }
}

pub fn normalize_zoom_return_mode(raw: &str) -> Result<String, String> {
    let v = raw.trim().to_ascii_lowercase();
    if matches!(v.as_str(), "keep_portfolio_mode" | "apply_window_threshold") {
        Ok(v)
    } else {
        Err("zoom_return_mode must be keep_portfolio_mode or apply_window_threshold".into())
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
        ("zero_knowledge_mode", "ALTER TABLE users ADD COLUMN zero_knowledge_mode INTEGER NOT NULL DEFAULT 0;"),
        ("allow_daily_cas_requests", "ALTER TABLE users ADD COLUMN allow_daily_cas_requests INTEGER NOT NULL DEFAULT 0;"),
        ("must_change_password", "ALTER TABLE users ADD COLUMN must_change_password INTEGER NOT NULL DEFAULT 0;"),
        ("password_changed_at", "ALTER TABLE users ADD COLUMN password_changed_at TEXT NOT NULL DEFAULT '';"),
    ] {
        if !cols.iter().any(|c| c == col) { conn.execute(ddl, []).map_err(|e| format!("Failed adding {col}: {e}"))?; }
    }
    conn.execute_batch("CREATE TABLE IF NOT EXISTS user_preferences (user_id TEXT PRIMARY KEY, live_updates_enabled INTEGER NOT NULL DEFAULT 1, hitl_reversal_level TEXT NOT NULL DEFAULT 'always', short_horizon_return_mode TEXT NOT NULL DEFAULT 'simple_under_1y', zoom_return_mode TEXT NOT NULL DEFAULT 'keep_portfolio_mode', sec_112a_buffer REAL NOT NULL DEFAULT 0.0, preferred_timezone TEXT NOT NULL DEFAULT '', gemini_api_key TEXT NOT NULL DEFAULT '', ai_features_json TEXT NOT NULL DEFAULT '{}', updated_at TEXT NOT NULL DEFAULT (datetime('now')), FOREIGN KEY (user_id) REFERENCES users(user_id) ON DELETE CASCADE);").map_err(|e| e.to_string())?;
    let mut p_st = conn.prepare("PRAGMA table_info(user_preferences);").map_err(|e| e.to_string())?;
    let p_cols: Vec<String> = p_st.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    if !p_cols.iter().any(|c| c == "sec_112a_buffer") {
        let _ = conn.execute("ALTER TABLE user_preferences ADD COLUMN sec_112a_buffer REAL NOT NULL DEFAULT 0.0;", []);
    }
    let has_legacy_prefs = cols.iter().any(|c| matches!(c.as_str(), "live_updates_enabled" | "hitl_reversal_level" | "short_horizon_return_mode" | "zoom_return_mode" | "preferred_timezone" | "gemini_api_key" | "ai_features_json"));
    if has_legacy_prefs {
        let col_expr = |name: &str, def_sql: &str| if cols.iter().any(|c| c == name) { name.to_string() } else { def_sql.to_string() };
        let sel = format!(
            "SELECT user_id, {}, {}, {}, {}, {}, {}, {}, {}, COALESCE(NULLIF(updated_at,''), datetime('now')) FROM users",
            col_expr("live_updates_enabled", "1"), col_expr("hitl_reversal_level", "'always'"),
            col_expr("short_horizon_return_mode", "'simple_under_1y'"), col_expr("zoom_return_mode", "'keep_portfolio_mode'"),
            col_expr("sec_112a_buffer", "0.0"), col_expr("preferred_timezone", "''"),
            col_expr("gemini_api_key", "''"), col_expr("ai_features_json", "'{}'"),
        );
        let _ = conn.execute(&format!("INSERT OR IGNORE INTO user_preferences (user_id, live_updates_enabled, hitl_reversal_level, short_horizon_return_mode, zoom_return_mode, sec_112a_buffer, preferred_timezone, gemini_api_key, ai_features_json, updated_at) {sel}"), []);
        for leg in ["live_updates_enabled", "hitl_reversal_level", "short_horizon_return_mode", "zoom_return_mode", "sec_112a_buffer", "preferred_timezone", "gemini_api_key", "ai_features_json"] {
            if cols.iter().any(|c| c == leg) { let _ = conn.execute(&format!("ALTER TABLE users DROP COLUMN {leg};"), []); }
        }
    }
    let _ = conn.execute("INSERT OR IGNORE INTO user_preferences (user_id) SELECT user_id FROM users", []);
    let _ = conn.execute("UPDATE users SET password_changed_at = COALESCE(NULLIF(created_at, ''), datetime('now')) WHERE TRIM(password_changed_at) = ''", []);
    let _ = conn.execute_batch("CREATE TABLE IF NOT EXISTS user_password_history (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id TEXT NOT NULL, password_hash TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT (datetime('now')), FOREIGN KEY (user_id) REFERENCES users(user_id) ON DELETE CASCADE); CREATE INDEX IF NOT EXISTS idx_pw_hist_user ON user_password_history(user_id, id DESC);");
    let _ = conn.execute("INSERT INTO user_password_history (user_id, password_hash, created_at) SELECT u.user_id, u.password_hash, COALESCE(NULLIF(u.password_changed_at, ''), datetime('now')) FROM users u WHERE NOT EXISTS (SELECT 1 FROM user_password_history h WHERE h.user_id = u.user_id)", []);
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap_or(0);
    let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).unwrap_or(0);
    if total > 0 && admins == 0 { let _ = conn.execute("UPDATE users SET role = 'admin' WHERE rowid = (SELECT MIN(rowid) FROM users)", []); }
    crate::auth::sharing::ensure_sharing_tables(conn)
}

pub fn get_user_gemini_api_key(conn: &Connection, user_id: &str) -> Option<String> {
    let clean_id = normalize_user_id(user_id).ok()?;
    conn.query_row("SELECT gemini_api_key FROM user_preferences WHERE user_id = ?1", params![clean_id], |r| r.get::<_, String>(0))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn compute_password_change_requirement(admin_forced: bool, pw_changed_at: &str) -> (bool, String) {
    if admin_forced { return (true, "admin_reset".to_string()); }
    let max_days = crate::auth::config::AuthModuleConfig::load().password_max_age_days;
    if max_days == 0 { return (false, String::new()); }
    let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(pw_changed_at.trim(), "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(pw_changed_at.trim(), "%Y-%m-%dT%H:%M:%S")) else {
        return (false, String::new());
    };
    let age_days = (chrono::Utc::now().naive_utc() - ndt).num_days();
    if age_days >= i64::from(max_days) {
        (true, format!("expired_{max_days}d"))
    } else {
        (false, String::new())
    }
}

pub const USER_PROFILE_SELECT_SQL: &str =
    "SELECT u.user_id, u.display_name, u.email, u.role, COALESCE(p.live_updates_enabled, 1),
            COALESCE(p.hitl_reversal_level, 'always'), COALESCE(p.short_horizon_return_mode, 'simple_under_1y'),
            COALESCE(p.zoom_return_mode, 'keep_portfolio_mode'), COALESCE(p.preferred_timezone, ''),
            COALESCE(p.gemini_api_key, ''), COALESCE(p.ai_features_json, '{}'),
            u.zero_knowledge_mode, u.allow_daily_cas_requests, u.must_change_password,
            u.password_changed_at, u.created_at, u.updated_at, COALESCE(p.sec_112a_buffer, 0.0)
     FROM users u LEFT JOIN user_preferences p ON p.user_id = u.user_id";

pub fn map_user_profile_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserProfile> {
    let raw_key: String = r.get(9)?;
    let raw_ai: String = r.get(10)?;
    let zk_mode: bool = r.get::<_, i64>(11)? != 0;
    let allow_daily: bool = r.get::<_, i64>(12)? != 0;
    let forced: bool = r.get::<_, i64>(13)? != 0;
    let pw_at: String = r.get(14)?;
    let raw_ca: String = r.get(15)?;
    let raw_ua: String = r.get(16)?;
    let buf_val: f64 = r.get::<_, f64>(17).unwrap_or(0.0).max(0.0);
    let (must_change, reason) = compute_password_change_requirement(forced, &pw_at);
    let ai_features: AiFeaturePrefs = serde_json::from_str(&raw_ai).unwrap_or_default();
    Ok(UserProfile {
        user_id: r.get(0)?, display_name: r.get(1)?, email: r.get(2)?, role: r.get(3)?,
        live_updates_enabled: r.get::<_, i64>(4)? != 0, hitl_reversal_level: r.get(5)?,
        short_horizon_return_mode: r.get(6)?, zoom_return_mode: r.get(7)?,
        sec_112a_buffer: buf_val, preferred_timezone: r.get(8)?,
        has_gemini_api_key: !raw_key.trim().is_empty(), ai_features,
        zero_knowledge_mode: zk_mode, allow_daily_cas_requests: allow_daily,
        must_change_password: must_change, password_change_reason: reason,
        created_at: crate::utils::utc_db_to_iso(&raw_ca),
        updated_at: crate::utils::utc_db_to_iso(&raw_ua),
    })
}

pub fn get_user_profile(conn: &Connection, user_id: &str) -> Result<UserProfile, String> {
    let clean_id = normalize_user_id(user_id)?;
    let sql = format!("{USER_PROFILE_SELECT_SQL} WHERE u.user_id = ?1");
    conn.query_row(&sql, params![clean_id], map_user_profile_row)
        .map_err(|e| format!("Failed loading user profile: {e}"))
}

pub fn update_user_profile(conn: &Connection, user_id: &str, display_name: &str, email: &str, live_updates: Option<bool>, hitl_level: Option<&str>, return_mode: Option<&str>, zoom_mode: Option<&str>, preferred_tz: Option<&str>, zero_knowledge: Option<bool>, new_gemini_key: Option<&str>, clear_gemini_key: bool, ai_features: Option<&AiFeaturePrefs>, sec_112a_buffer: Option<f64>) -> Result<UserProfile, String> {
    let cfg = crate::auth::config::AuthModuleConfig::load();
    let clean_id = normalize_user_id(user_id)?;
    let (name_clean, email_clean) = (display_name.trim(), email.trim());
    if name_clean.len() > cfg.max_display_name_length { return Err(format!("Display name must be {} characters or fewer", cfg.max_display_name_length)); }
    if !email_clean.is_empty() && (!email_clean.contains('@') || email_clean.len() > cfg.max_email_length) { return Err("Please enter a valid email address".into()); }
    if zero_knowledge == Some(true) {
        let shares: i64 = conn.query_row("SELECT COUNT(*) FROM portfolio_shares WHERE owner_user_id = ?1", params![clean_id], |r| r.get(0)).unwrap_or(0);
        if shares > 0 { return Err("Revoke all outgoing portfolio shares before enabling Strict Zero-Knowledge mode.".into()); }
    }
    let norm_hitl = match hitl_level { Some(v) => Some(normalize_hitl_level(v)?), None => None };
    let norm_ret = match return_mode { Some(v) => Some(normalize_return_mode(v)?), None => None };
    let norm_zoom = match zoom_mode { Some(v) => Some(normalize_zoom_return_mode(v)?), None => None };
    let norm_tz = match preferred_tz { Some(v) => Some(normalize_preferred_timezone(v)?), None => None };
    let key_patch: Option<String> = if clear_gemini_key { Some(String::new()) } else { new_gemini_key.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string) };
    let ai_json_patch: Option<String> = ai_features.and_then(|f| serde_json::to_string(f).ok());
    let clean_buf = sec_112a_buffer.filter(|v| v.is_finite()).map(|v| v.max(0.0));
    conn.execute("UPDATE users SET display_name = ?1, email = ?2, zero_knowledge_mode = COALESCE(?3, zero_knowledge_mode), portfolio_key_hex = CASE WHEN COALESCE(?3, zero_knowledge_mode) = 1 THEN '' ELSE portfolio_key_hex END, updated_at = datetime('now') WHERE user_id = ?4", params![name_clean, email_clean, zero_knowledge.map(|b| b as i64), clean_id]).map_err(|e| e.to_string())?;
    conn.execute("INSERT OR IGNORE INTO user_preferences (user_id) VALUES (?1)", params![clean_id]).map_err(|e| e.to_string())?;
    conn.execute("UPDATE user_preferences SET live_updates_enabled = COALESCE(?1, live_updates_enabled), hitl_reversal_level = COALESCE(?2, hitl_reversal_level), short_horizon_return_mode = COALESCE(?3, short_horizon_return_mode), zoom_return_mode = COALESCE(?4, zoom_return_mode), preferred_timezone = COALESCE(?5, preferred_timezone), gemini_api_key = COALESCE(?6, gemini_api_key), ai_features_json = COALESCE(?7, ai_features_json), sec_112a_buffer = COALESCE(?8, sec_112a_buffer), updated_at = datetime('now') WHERE user_id = ?9", params![live_updates.map(|b| b as i64), norm_hitl, norm_ret, norm_zoom, norm_tz, key_patch, ai_json_patch, clean_buf, clean_id]).map_err(|e| e.to_string())?;
    get_user_profile(conn, &clean_id)
}
