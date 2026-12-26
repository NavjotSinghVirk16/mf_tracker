use argon2::Argon2;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{env, path::PathBuf};

const SALT: &[u8] = b"mf_browser_auto_schedule_v1_2026";

#[derive(Debug, Clone)]
pub struct BrowserScheduleRecord {
    pub user_id: String,
    pub interval_days: u32,
    pub vault_password: String,
    pub last_requested_at: Option<String>,
    pub last_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserScheduleDto {
    pub interval_days: u32,
    #[serde(default)]
    pub vault_password: Option<String>,
    #[serde(default)]
    pub has_vault_password: bool,
    #[serde(default)]
    pub last_requested_at: Option<String>,
    #[serde(default)]
    pub last_status: Option<String>,
}

fn open_db() -> Result<Connection, String> {
    let data_dir = env::var("DATA_DIR").unwrap_or_else(|_| "./data".into());
    let admin_user = env::var("ADMIN_USER").map_err(|_| "ADMIN_USER not set".to_string())?;
    let admin_pass = env::var("ADMIN_PASSWORD").map_err(|_| "ADMIN_PASSWORD not set".to_string())?;
    let mut key = [0u8; 32];
    Argon2::default().hash_password_into(format!("{}:{}", admin_user.trim(), admin_pass).as_bytes(), SALT, &mut key)
        .map_err(|e| format!("Key derivation failed: {e}"))?;
    let conn = Connection::open(PathBuf::from(data_dir).join("browser_auto.db")).map_err(|e| e.to_string())?;
    conn.execute_batch(&format!("PRAGMA key = \"x'{}'\"; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;", hex::encode(key)))
        .map_err(|e| format!("SQLCipher init failed: {e}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS browser_schedules (
            user_id TEXT PRIMARY KEY, interval_days INTEGER NOT NULL DEFAULT 0,
            vault_password TEXT NOT NULL DEFAULT '', last_requested_at TEXT, last_status TEXT
        );"
    ).map_err(|e| e.to_string())?;
    Ok(conn)
}
pub fn get_schedule(user_id: &str) -> Result<BrowserScheduleDto, String> {
    let conn = open_db()?;
    let rec: Option<BrowserScheduleRecord> = conn.query_row(
        "SELECT user_id, interval_days, vault_password, last_requested_at, last_status FROM browser_schedules WHERE user_id = ?1",
        params![user_id.trim().to_lowercase()],

        |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, interval_days: r.get::<_, i64>(1)?.max(0) as u32, vault_password: r.get(2)?, last_requested_at: r.get(3)?, last_status: r.get(4)? }),
    ).optional().map_err(|e| e.to_string())?;
    Ok(match rec {
        Some(r) => BrowserScheduleDto { interval_days: r.interval_days, vault_password: None, has_vault_password: !r.vault_password.is_empty(), last_requested_at: r.last_requested_at, last_status: r.last_status },
        None => BrowserScheduleDto { interval_days: 0, vault_password: None, has_vault_password: false, last_requested_at: None, last_status: None },
    })
}

pub fn upsert_schedule(user_id: &str, days: u32, new_vault_pw: Option<&str>) -> Result<BrowserScheduleDto, String> {
    let uid = user_id.trim().to_lowercase();
    let conn = open_db()?;
    let old_pw: String = conn.query_row("SELECT vault_password FROM browser_schedules WHERE user_id = ?1", params![uid], |r| r.get(0)).optional().unwrap_or(None).unwrap_or_default();
    let pw = new_vault_pw.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or(old_pw);
    if days > 0 && pw.is_empty() {
        return Err("Vault Password is required when scheduling automatic CAS requests.".into());
    }
    conn.execute(
        "INSERT INTO browser_schedules (user_id, interval_days, vault_password) VALUES (?1, ?2, ?3)
         ON CONFLICT(user_id) DO UPDATE SET interval_days = excluded.interval_days, vault_password = excluded.vault_password",
        params![uid, days as i64, pw],
    ).map_err(|e| e.to_string())?;
    get_schedule(&uid)
}

pub fn record_submission(user_id: &str, status: &str) {
    if let Ok(conn) = open_db() {
        let _ = conn.execute(
            "INSERT INTO browser_schedules (user_id, interval_days, vault_password, last_requested_at, last_status) VALUES (?1, 0, '', datetime('now'), ?2)
             ON CONFLICT(user_id) DO UPDATE SET last_requested_at = datetime('now'), last_status = excluded.last_status",
            params![user_id.trim().to_lowercase(), status],
        );
    }
}

pub fn list_active_schedules() -> Result<Vec<BrowserScheduleRecord>, String> {
    let conn = open_db()?;
    let mut st = conn.prepare("SELECT user_id, interval_days, vault_password, last_requested_at, last_status FROM browser_schedules WHERE interval_days > 0").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, interval_days: r.get::<_, i64>(1)?.max(0) as u32, vault_password: r.get(2)?, last_requested_at: r.get(3)?, last_status: r.get(4)? })).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
