use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const STORE_SALT: &[u8] = b"mf_cams_automation_store_v1_2026";

#[derive(Debug, Clone)]
pub struct UserCamsRecord {
    pub user_id: String,
    pub enabled: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_username: String,
    pub imap_app_password: String,
    pub imap_mailbox: String,
    pub unseen_only: bool,
    pub max_emails_to_fetch: usize,
    pub subject_filter: Option<String>,
    pub cams_pan: String,
    pub cas_pdf_password: String,
    pub vault_password: String,
    pub last_sync_at: Option<String>,
    pub last_sync_status: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UserCamsSettingsView {
    pub user_id: String,
    pub server_auto_enabled: bool,
    pub enabled: bool,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_username: String,
    pub has_imap_app_password: bool,
    pub imap_mailbox: String,
    pub unseen_only: bool,
    pub max_emails_to_fetch: usize,
    pub subject_filter: String,
    pub cams_pan: String,
    pub has_cas_pdf_password: bool,
    pub has_vault_password: bool,
    pub poll_interval_secs: u64,
    pub next_poll_in_secs: Option<u64>,
    pub last_sync_at: Option<String>,
    pub last_sync_status: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct UpsertUserCamsSettings {
    pub enabled: bool,
    #[serde(default = "default_imap_host")]
    pub imap_host: String,
    #[serde(default = "default_imap_port")]
    pub imap_port: u16,
    pub imap_username: String,
    #[serde(default)]
    pub imap_app_password: Option<String>,
    #[serde(default = "default_mailbox")]
    pub imap_mailbox: String,
    #[serde(default = "default_true")]
    pub unseen_only: bool,
    #[serde(default = "default_max_emails")]
    pub max_emails_to_fetch: usize,
    #[serde(default)]
    pub subject_filter: Option<String>,
    #[serde(default)]
    pub cams_pan: String,
    #[serde(default)]
    pub cas_pdf_password: Option<String>,
    #[serde(default)]
    pub vault_password: Option<String>,
}

fn default_imap_host() -> String { crate::cams_automation::config::CamsAutoConfig::from_env().map(|c| c.imap_host).unwrap_or_default() }
fn default_imap_port() -> u16 { crate::cams_automation::config::CamsAutoConfig::from_env().map(|c| c.imap_port).unwrap_or(993) }
fn default_mailbox() -> String { crate::cams_automation::config::CamsAutoConfig::from_env().map(|c| c.imap_mailbox).unwrap_or_else(|_| "INBOX".into()) }
fn default_true() -> bool { true }
fn default_max_emails() -> usize { crate::cams_automation::config::CamsAutoConfig::from_env().map(|c| c.max_emails_to_fetch.max(1)).unwrap_or(1) }

fn open_store_db() -> Result<Connection, String> {
    let conn = crate::state::open_service_encrypted_db("cams_automation.db", STORE_SALT)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS user_cams_configs (
            user_id TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 0, imap_host TEXT NOT NULL DEFAULT '',
            imap_port INTEGER NOT NULL DEFAULT 993, imap_username TEXT NOT NULL DEFAULT '', imap_app_password TEXT NOT NULL DEFAULT '',
            imap_mailbox TEXT NOT NULL DEFAULT 'INBOX', unseen_only INTEGER NOT NULL DEFAULT 1, max_emails_to_fetch INTEGER NOT NULL DEFAULT 1,
            subject_filter TEXT NOT NULL DEFAULT '', cams_pan TEXT NOT NULL DEFAULT '',
            cas_pdf_password TEXT NOT NULL DEFAULT '', vault_password TEXT NOT NULL DEFAULT '',
            request_interval_days INTEGER NOT NULL DEFAULT 0, last_cas_request_at TEXT,
            last_sync_at TEXT, last_sync_status TEXT, updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE TABLE IF NOT EXISTS staged_cas_pdfs (
            id INTEGER PRIMARY KEY AUTOINCREMENT, user_id TEXT NOT NULL, filename TEXT NOT NULL,
            pdf_blob BLOB NOT NULL, fetched_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_staged_cas_pdfs_user ON staged_cas_pdfs(user_id, id ASC);"
    ).map_err(|e| format!("Schema init failed: {e}"))?;
    let _ = conn.execute("ALTER TABLE user_cams_configs ADD COLUMN unseen_only INTEGER NOT NULL DEFAULT 1;", []);
    let _ = conn.execute("ALTER TABLE user_cams_configs ADD COLUMN max_emails_to_fetch INTEGER NOT NULL DEFAULT 1;", []);
    let _ = conn.execute("ALTER TABLE user_cams_configs ADD COLUMN request_interval_days INTEGER NOT NULL DEFAULT 0;", []);
    let _ = conn.execute("ALTER TABLE user_cams_configs ADD COLUMN last_cas_request_at TEXT;", []);
    Ok(conn)
}
fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserCamsRecord> {
    let subj: String = r.get(9)?;
    Ok(UserCamsRecord {
        user_id: r.get(0)?, enabled: r.get::<_, i64>(1)? != 0, imap_host: r.get(2)?,
        imap_port: r.get::<_, i64>(3)? as u16, imap_username: r.get(4)?, imap_app_password: r.get(5)?,
        imap_mailbox: r.get(6)?, unseen_only: r.get::<_, i64>(7)? != 0,
        max_emails_to_fetch: (r.get::<_, i64>(8)?.max(1)) as usize,
        subject_filter: if subj.trim().is_empty() { None } else { Some(subj) },
        cams_pan: r.get(10)?, cas_pdf_password: r.get(11)?, vault_password: r.get(12)?,
        last_sync_at: r.get(13)?, last_sync_status: r.get(14)?,
    })
}
pub fn get_user_record(user_id: &str) -> Result<Option<UserCamsRecord>, String> {
    let conn = open_store_db()?;
    conn.query_row(
        "SELECT user_id, enabled, imap_host, imap_port, imap_username, imap_app_password, imap_mailbox, unseen_only, max_emails_to_fetch, subject_filter, cams_pan, cas_pdf_password, vault_password, last_sync_at, last_sync_status FROM user_cams_configs WHERE user_id = ?1",
        params![user_id.trim().to_lowercase()], map_row,
    ).optional().map_err(|e| e.to_string())
}

pub fn list_enabled_records() -> Result<Vec<UserCamsRecord>, String> {
    let conn = open_store_db()?;
    let mut stmt = conn.prepare(
        "SELECT user_id, enabled, imap_host, imap_port, imap_username, imap_app_password, imap_mailbox, unseen_only, max_emails_to_fetch, subject_filter, cams_pan, cas_pdf_password, vault_password, last_sync_at, last_sync_status FROM user_cams_configs WHERE enabled = 1"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], map_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn record_sync_outcome(user_id: &str, status_msg: &str) {
    if let Ok(conn) = open_store_db() {
        let _ = conn.execute(
            "UPDATE user_cams_configs SET last_sync_at = datetime('now'), last_sync_status = ?1 WHERE user_id = ?2",
            params![status_msg, user_id.trim().to_lowercase()],
        );
    }
}

pub fn enqueue_staged_cas_pdf(user_id: &str, filename: &str, pdf_bytes: &[u8]) -> Result<(), String> {
    let conn = open_store_db()?;
    conn.execute("INSERT INTO staged_cas_pdfs (user_id, filename, pdf_blob) VALUES (?1, ?2, ?3)", params![user_id.trim().to_lowercase(), filename, pdf_bytes]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn drain_staged_cas_pdfs(user_id: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let uid = user_id.trim().to_lowercase();
    let conn = open_store_db()?;
    let mut st = conn.prepare("SELECT filename, pdf_blob FROM staged_cas_pdfs WHERE user_id = ?1 ORDER BY id ASC").map_err(|e| e.to_string())?;
    let items: Vec<(String, Vec<u8>)> = st.query_map(params![uid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    drop(st);
    if !items.is_empty() {
        let _ = conn.execute("DELETE FROM staged_cas_pdfs WHERE user_id = ?1", params![uid]);
    }
    Ok(items)
}
pub fn upsert_user_settings(user_id: &str, inp: &UpsertUserCamsSettings) -> Result<UserCamsSettingsView, String> {
    let uid = user_id.trim().to_lowercase();
    let server_enabled = crate::cams_automation::config::CamsAutoConfig::from_env().map(|c| c.enabled).unwrap_or(false);
    if inp.enabled && !server_enabled {
        return Err("Automatic background email polling is disabled by the server administrator.".into());
    }
    let existing = get_user_record(&uid)?;
    let pick = |new_val: &Option<String>, old_fn: fn(&UserCamsRecord) -> &str| -> String {
        new_val.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
            .or_else(|| existing.as_ref().map(|e| old_fn(e).to_string())).unwrap_or_default()
    };
    let app_pwd = pick(&inp.imap_app_password, |e| &e.imap_app_password);
    let cas_pwd = pick(&inp.cas_pdf_password, |e| &e.cas_pdf_password);
    let vault_pwd = pick(&inp.vault_password, |e| &e.vault_password);
    let host = if inp.imap_host.trim().is_empty() { default_imap_host() } else { inp.imap_host.trim().to_string() };
    let mailbox = if inp.imap_mailbox.trim().is_empty() { default_mailbox() } else { inp.imap_mailbox.trim().to_string() };
    let subj = inp.subject_filter.as_deref().map(str::trim).unwrap_or("").to_string();

    let max_fetch = inp.max_emails_to_fetch.max(1) as i64;
    let conn = open_store_db()?;
    conn.execute(
        "INSERT INTO user_cams_configs (user_id, enabled, imap_host, imap_port, imap_username, imap_app_password, imap_mailbox, unseen_only, max_emails_to_fetch, subject_filter, cams_pan, cas_pdf_password, vault_password, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, datetime('now'))
         ON CONFLICT(user_id) DO UPDATE SET enabled=excluded.enabled, imap_host=excluded.imap_host, imap_port=excluded.imap_port, imap_username=excluded.imap_username, imap_app_password=excluded.imap_app_password, imap_mailbox=excluded.imap_mailbox, unseen_only=excluded.unseen_only, max_emails_to_fetch=excluded.max_emails_to_fetch, subject_filter=excluded.subject_filter, cams_pan=excluded.cams_pan, cas_pdf_password=excluded.cas_pdf_password, vault_password=excluded.vault_password, updated_at=datetime('now')",
        params![uid, inp.enabled as i64, host, inp.imap_port as i64, inp.imap_username.trim(), app_pwd, mailbox, inp.unseen_only as i64, max_fetch, subj, inp.cams_pan.trim().to_uppercase(), cas_pwd, vault_pwd],
    ).map_err(|e| format!("Save settings failed: {e}"))?;
    get_user_view(&uid)
}

pub fn get_user_view(user_id: &str) -> Result<UserCamsSettingsView, String> {
    let uid = user_id.trim().to_lowercase();
    let cfg = crate::cams_automation::config::CamsAutoConfig::from_env().unwrap_or_default();
    let server_auto_enabled = cfg.enabled;
    let (poll_interval_secs, next_poll_in_secs) =
        (cfg.poll_interval_secs.max(30), crate::cams_automation::services::sync::next_poll_in_secs());
    Ok(match get_user_record(&uid)? {
        Some(r) => UserCamsSettingsView {
            user_id: r.user_id, server_auto_enabled, enabled: server_auto_enabled && r.enabled,
            imap_host: r.imap_host, imap_port: r.imap_port, imap_username: r.imap_username,
            has_imap_app_password: !r.imap_app_password.is_empty(), imap_mailbox: r.imap_mailbox,
            unseen_only: r.unseen_only, max_emails_to_fetch: r.max_emails_to_fetch,
            subject_filter: r.subject_filter.unwrap_or_default(), cams_pan: r.cams_pan,
            has_cas_pdf_password: !r.cas_pdf_password.is_empty(), has_vault_password: !r.vault_password.is_empty(),
            poll_interval_secs, next_poll_in_secs,
            last_sync_at: r.last_sync_at.map(|s| crate::utils::utc_db_to_iso(&s)), last_sync_status: r.last_sync_status,
        },
        None => UserCamsSettingsView {
            user_id: uid, server_auto_enabled, enabled: false, imap_host: default_imap_host(),
            imap_port: default_imap_port(), imap_username: String::new(), has_imap_app_password: false,
            imap_mailbox: default_mailbox(), unseen_only: cfg.unseen_only,
            max_emails_to_fetch: default_max_emails(), subject_filter: String::new(),
            cams_pan: String::new(), has_cas_pdf_password: false, has_vault_password: false,
            poll_interval_secs, next_poll_in_secs,
            last_sync_at: None, last_sync_status: None,
        },
    })
}
