use crate::browser_auto::config::BrowserAutoConfig;
use chrono::{DateTime, NaiveDateTime, NaiveTime, TimeZone, Utc};
use rand::Rng;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const SALT: &[u8] = b"mf_browser_auto_schedule_v1_2026";

#[derive(Debug, Clone)]
pub struct BrowserScheduleRecord {
    pub user_id: String,
    pub enabled: bool,
    pub interval_days: u32,
    pub last_requested_at: Option<String>,
    pub last_status: Option<String>,
    pub failed_attempts: u32,
    pub next_retry_at: Option<String>,
    pub next_scheduled_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserScheduleDto {
    #[serde(default)]
    pub enabled: Option<bool>,
    pub interval_days: u32,
    #[serde(default)]
    pub fetch_full_history_now: bool,
    #[serde(default)]
    pub min_interval_days: u32,
    #[serde(default)]
    pub last_requested_at: Option<String>,
    #[serde(default)]
    pub last_status: Option<String>,
    #[serde(default)]
    pub failed_attempts: u32,
    #[serde(default)]
    pub next_retry_at: Option<String>,
    #[serde(default)]
    pub next_scheduled_at: Option<String>,
}

fn open_db() -> Result<Connection, String> {
    let conn = crate::state::open_service_encrypted_db("browser_auto.db", SALT)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS browser_schedules (
            user_id TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1,
            interval_days INTEGER NOT NULL DEFAULT 0,
            vault_password TEXT NOT NULL DEFAULT '', last_requested_at TEXT, last_status TEXT,
            failed_attempts INTEGER NOT NULL DEFAULT 0, next_retry_at TEXT, next_scheduled_at TEXT
        );"
    ).map_err(|e| e.to_string())?;
    for ddl in [
        "ALTER TABLE browser_schedules ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1;",
        "ALTER TABLE browser_schedules ADD COLUMN failed_attempts INTEGER NOT NULL DEFAULT 0;",
        "ALTER TABLE browser_schedules ADD COLUMN next_retry_at TEXT;",
        "ALTER TABLE browser_schedules ADD COLUMN next_scheduled_at TEXT;",
    ] { let _ = conn.execute(ddl, []); }
    Ok(conn)
}

pub fn min_interval_days_for_privilege(is_privileged: bool) -> u32 {
    let cfg = BrowserAutoConfig::load();
    if is_privileged { cfg.privileged_min_request_interval_days.max(1) } else { cfg.standard_min_request_interval_days.max(1) }
}

pub fn parse_utc_db_ts(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() { return None; }
    DateTime::parse_from_rfc3339(s).map(|dt| dt.with_timezone(&Utc)).ok().or_else(|| {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").map(|ndt| Utc.from_utc_datetime(&ndt)).ok()
    })
}

pub fn compute_next_scheduled_utc(conn: &Connection, uid: &str, base_utc: DateTime<Utc>, interval_days: u32, cfg: &BrowserAutoConfig) -> DateTime<Utc> {
    let tz = crate::utils::configured_tz();
    let target_date = base_utc.with_timezone(&tz).date_naive() + chrono::Duration::days(interval_days.max(1) as i64);
    let base_time = NaiveTime::from_hms_opt(cfg.request_ist_hour.min(23), cfg.request_ist_minute.min(59), 0).unwrap_or_else(|| NaiveTime::from_hms_opt(8, 0, 0).unwrap());
    let anchor_local = tz.from_local_datetime(&target_date.and_time(base_time)).single()
        .or_else(|| tz.from_local_datetime(&target_date.and_time(base_time)).earliest())
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|| base_utc + chrono::Duration::days(interval_days.max(1) as i64));
    let other_times: Vec<DateTime<Utc>> = conn.prepare("SELECT next_scheduled_at FROM browser_schedules WHERE user_id != ?1 AND enabled = 1 AND next_scheduled_at IS NOT NULL")
        .ok().and_then(|mut st| st.query_map(params![uid], |r| r.get::<_, String>(0)).ok().map(|rows| rows.flatten().filter_map(|s| parse_utc_db_ts(&s)).collect()))
        .unwrap_or_default();
    let jitter_max = cfg.schedule_jitter_mins as i64;
    let gap_secs = cfg.min_user_gap_secs as i64;
    let mut rng = rand::thread_rng();
    for _ in 0..16 {
        let offset_mins = if jitter_max > 0 { rng.gen_range(-jitter_max..=jitter_max) } else { 0 };
        let cand = anchor_local + chrono::Duration::minutes(offset_mins);
        if other_times.iter().all(|o| (cand - *o).num_seconds().abs() >= gap_secs) { return cand; }
    }
    anchor_local + chrono::Duration::seconds(gap_secs)
}

pub fn get_schedule(user_id: &str, is_privileged: bool) -> Result<BrowserScheduleDto, String> {
    let conn = open_db()?;
    let min_days = min_interval_days_for_privilege(is_privileged);
    let rec: Option<BrowserScheduleRecord> = conn.query_row(
        "SELECT user_id, enabled, interval_days, last_requested_at, last_status, failed_attempts, next_retry_at, next_scheduled_at FROM browser_schedules WHERE user_id = ?1",
        params![user_id.trim().to_lowercase()],

        |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, enabled: r.get::<_, i64>(1)? != 0, interval_days: r.get::<_, i64>(2)?.max(0) as u32, last_requested_at: r.get(3)?, last_status: r.get(4)?, failed_attempts: r.get::<_, i64>(5).unwrap_or(0).max(0) as u32, next_retry_at: r.get(6)?, next_scheduled_at: r.get(7)? }),
    ).optional().map_err(|e| e.to_string())?;
    Ok(match rec {
        Some(r) => BrowserScheduleDto {
            enabled: Some(r.enabled && r.interval_days > 0), interval_days: r.interval_days, fetch_full_history_now: false, min_interval_days: min_days,
            last_requested_at: r.last_requested_at.map(|s| crate::utils::utc_db_to_iso(&s)), last_status: r.last_status,
            failed_attempts: r.failed_attempts, next_retry_at: r.next_retry_at.map(|s| crate::utils::utc_db_to_iso(&s)),
            next_scheduled_at: r.next_scheduled_at.map(|s| crate::utils::utc_db_to_iso(&s)),
        },
        None => BrowserScheduleDto { enabled: Some(false), interval_days: 0, fetch_full_history_now: false, min_interval_days: min_days, last_requested_at: None, last_status: None, failed_attempts: 0, next_retry_at: None, next_scheduled_at: None },
    })
}

pub fn upsert_schedule(user_id: &str, enabled_opt: Option<bool>, days: u32, is_privileged: bool) -> Result<BrowserScheduleDto, String> {
    let uid = user_id.trim().to_lowercase();
    let cfg = BrowserAutoConfig::load();
    let min_days = min_interval_days_for_privilege(is_privileged);
    let is_en = enabled_opt.unwrap_or(days > 0) && days > 0;
    if is_en && days < min_days {
        return Err(format!("Minimum CAS request interval for your account is {min_days} day(s)."));
    }
    let conn = open_db()?;
    let prev_last: Option<String> = conn.query_row("SELECT last_requested_at FROM browser_schedules WHERE user_id = ?1", params![uid], |r| r.get(0)).optional().unwrap_or(None);
    let next_sched = if is_en {
        prev_last.as_deref().and_then(parse_utc_db_ts).map(|base| compute_next_scheduled_utc(&conn, &uid, base, days, &cfg).format("%Y-%m-%d %H:%M:%S").to_string())
    } else { None };
    conn.execute(
        "INSERT INTO browser_schedules (user_id, enabled, interval_days, failed_attempts, next_retry_at, next_scheduled_at) VALUES (?1, ?2, ?3, 0, NULL, ?4)
         ON CONFLICT(user_id) DO UPDATE SET enabled = excluded.enabled, interval_days = excluded.interval_days, failed_attempts = 0, next_retry_at = NULL, next_scheduled_at = excluded.next_scheduled_at",
        params![uid, is_en as i64, days as i64, next_sched],
    ).map_err(|e| e.to_string())?;
    get_schedule(&uid, is_privileged)
}

pub fn record_submission(user_id: &str, status: &str, is_privileged: bool) -> Option<String> {
    let uid = user_id.trim().to_lowercase();
    let cfg = BrowserAutoConfig::load();
    let conn = open_db().ok()?;
    let cur: Option<(bool, u32)> = conn.query_row("SELECT enabled, interval_days FROM browser_schedules WHERE user_id = ?1", params![uid], |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, i64>(1)?.max(0) as u32))).optional().ok().flatten();
    let next_iso = if let Some((true, raw_days)) = cur && raw_days > 0 {
        let eff_days = raw_days.max(min_interval_days_for_privilege(is_privileged));
        let next_dt = compute_next_scheduled_utc(&conn, &uid, Utc::now(), eff_days, &cfg);
        Some(next_dt.format("%Y-%m-%d %H:%M:%S").to_string())
    } else { None };
    let _ = conn.execute(
        "INSERT INTO browser_schedules (user_id, enabled, interval_days, last_requested_at, last_status, failed_attempts, next_retry_at, next_scheduled_at) VALUES (?1, 0, 0, datetime('now'), ?2, 0, NULL, NULL)
         ON CONFLICT(user_id) DO UPDATE SET last_requested_at = datetime('now'), last_status = excluded.last_status, failed_attempts = 0, next_retry_at = NULL, next_scheduled_at = ?3",
        params![uid, status, next_iso],
    );
    next_iso.map(|s| crate::utils::utc_db_to_iso(&s))
}

pub fn record_failure(user_id: &str, err_msg: &str, is_privileged: bool) -> (u32, Option<String>, Option<String>) {
    let uid = user_id.trim().to_lowercase();
    let cfg = BrowserAutoConfig::load();
    let max_att = cfg.max_daily_attempts.max(1);
    let base_mins = cfg.retry_backoff_base_mins.max(1);
    let Ok(conn) = open_db() else { return (1, None, None); };
    let prev_att: u32 = conn.query_row("SELECT failed_attempts FROM browser_schedules WHERE user_id = ?1", params![uid], |r| r.get::<_, i64>(0)).unwrap_or(0).max(0) as u32;
    let attempt = prev_att + 1;
    let status_txt = format!("ERR (attempt {attempt}/{max_att}): {err_msg}");
    if attempt < max_att {
        let wait_mins = base_mins.saturating_mul(1_u64 << (attempt - 1));
        let retry_dt = Utc::now() + chrono::Duration::minutes(wait_mins as i64);
        let retry_db = retry_dt.format("%Y-%m-%d %H:%M:%S").to_string();
        let _ = conn.execute("UPDATE browser_schedules SET failed_attempts = ?1, next_retry_at = ?2, last_status = ?3 WHERE user_id = ?4", params![attempt as i64, retry_db, status_txt, uid]);
        (attempt, Some(crate::utils::utc_db_to_iso(&retry_db)), None)
    } else {
        let raw_days: u32 = conn.query_row("SELECT interval_days FROM browser_schedules WHERE user_id = ?1", params![uid], |r| r.get::<_, i64>(0)).unwrap_or(7).max(1) as u32;
        let eff_days = raw_days.max(min_interval_days_for_privilege(is_privileged));
        let next_dt = compute_next_scheduled_utc(&conn, &uid, Utc::now(), eff_days, &cfg);
        let next_db = next_dt.format("%Y-%m-%d %H:%M:%S").to_string();
        let _ = conn.execute("UPDATE browser_schedules SET failed_attempts = 0, next_retry_at = NULL, next_scheduled_at = ?1, last_status = ?2 WHERE user_id = ?3", params![next_db, status_txt, uid]);
        (attempt, None, Some(crate::utils::utc_db_to_iso(&next_db)))
    }
}

pub fn latest_global_request_utc() -> Option<DateTime<Utc>> {
    let conn = open_db().ok()?;
    let raw: Option<String> = conn.query_row("SELECT MAX(last_requested_at) FROM browser_schedules WHERE last_requested_at IS NOT NULL", [], |r| r.get(0)).ok().flatten();
    raw.as_deref().and_then(parse_utc_db_ts)
}

pub fn list_active_schedules() -> Result<Vec<BrowserScheduleRecord>, String> {
    let conn = open_db()?;
    let mut st = conn.prepare("SELECT user_id, enabled, interval_days, last_requested_at, last_status, failed_attempts, next_retry_at, next_scheduled_at FROM browser_schedules WHERE enabled = 1 AND interval_days > 0").map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| Ok(BrowserScheduleRecord { user_id: r.get(0)?, enabled: r.get::<_, i64>(1)? != 0, interval_days: r.get::<_, i64>(2)?.max(0) as u32, last_requested_at: r.get(3)?, last_status: r.get(4)?, failed_attempts: r.get::<_, i64>(5).unwrap_or(0).max(0) as u32, next_retry_at: r.get(6)?, next_scheduled_at: r.get(7)? })).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}
