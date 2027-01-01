use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const SALT: &[u8] = b"mf_browser_auto_schedule_v1_2026";

#[derive(Debug, Clone)]
pub struct BrowserScheduleRecord {
    pub user_id: String,
    pub enabled: bool,
    pub interval_days: u32,
    pub vault_password: String,
    pub last_requested_at: Option<String>,
    pub last_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserScheduleDto {
    #[serde(default)]
    pub enabled: Option<bool>,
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
    let conn = crate::state::open_service_encrypted_db("browser_auto.db", SALT)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS browser_schedules (
            user_id TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1,
            interval_days INTEGER NOT NULL DEFAULT 0,
            vault_password TEXT NOT NULL DEFAULT '', last_requested_at TEXT, last_status TEXT
        );"
    ).map_err(|e| e.to_string())?;
    let _ = conn.execute("ALTER TABLE browser_schedules ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1;", []);
    Ok(conn)
}
pub fn get_schedule(user_id: &str) -> Result<BrowserScheduleDto, String> {
    let conn = open_db()?;
    let rec: Option<BrowserScheduleRecord> = conn.query_row(
        "SELECT user_id, enabled, interval_days, vault_password, last_requested_at, last_status FROM browser_schedules WHERE user_id = ?1",
        params![user_id.trim().to_lowercase()],

        |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, enabled: r.get::<_, i64>(1)? != 0, interval_days: r.get::<_, i64>(2)?.max(0) as u32, vault_password: r.get(3)?, last_requested_at: r.get(4)?, last_status: r.get(5)? }),
    ).optional().map_err(|e| e.to_string())?;
    Ok(match rec {
        Some(r) => BrowserScheduleDto { enabled: Some(r.enabled && r.interval_days > 0), interval_days: r.interval_days, vault_password: None, has_vault_password: !r.vault_password.is_empty(), last_requested_at: r.last_requested_at.map(|s| crate::utils::utc_db_to_iso(&s)), last_status: r.last_status },
        None => BrowserScheduleDto { enabled: Some(false), interval_days: 0, vault_password: None, has_vault_password: false, last_requested_at: None, last_status: None },
    })
}

pub fn upsert_schedule(user_id: &str, enabled_opt: Option<bool>, days: u32, new_vault_pw: Option<&str>) -> Result<BrowserScheduleDto, String> {
    let uid = user_id.trim().to_lowercase();
    let conn = open_db()?;
    let old_pw: String = conn.query_row("SELECT vault_password FROM browser_schedules WHERE user_id = ?1", params![uid], |r| r.get(0)).optional().unwrap_or(None).unwrap_or_default();
    let pw = new_vault_pw.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or(old_pw);
    let is_en = enabled_opt.unwrap_or(days > 0) && days > 0;
    conn.execute(
        "INSERT INTO browser_schedules (user_id, enabled, interval_days, vault_password) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(user_id) DO UPDATE SET enabled = excluded.enabled, interval_days = excluded.interval_days, vault_password = excluded.vault_password",
        params![uid, is_en as i64, days as i64, pw],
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
    let mut st = conn.prepare("SELECT user_id, enabled, interval_days, vault_password, last_requested_at, last_status FROM browser_schedules WHERE enabled = 1 AND interval_days > 0").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, enabled: r.get::<_, i64>(1)? != 0, interval_days: r.get::<_, i64>(2)?.max(0) as u32, vault_password: r.get(3)?, last_requested_at: r.get(4)?, last_status: r.get(5)? })).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
