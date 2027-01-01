use crate::auth::users::repository::users::normalize_user_id;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ShareScopes {
    #[serde(default = "default_true")]
    pub can_chart: bool,
    #[serde(default = "default_true")]
    pub can_tax: bool,
    #[serde(default = "default_true")]
    pub can_transactions: bool,
    #[serde(default = "default_true")]
    pub can_export: bool,
}
fn default_true() -> bool { true }
impl Default for ShareScopes {
    fn default() -> Self { Self { can_chart: true, can_tax: true, can_transactions: true, can_export: true } }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ShareGrantDto { pub user_id: String, pub display_name: String, pub scopes: ShareScopes, pub granted_at: String }

#[derive(Debug, Clone, serde::Serialize)]
pub struct ShareCandidateDto { pub user_id: String, pub display_name: String }

pub fn ensure_sharing_tables(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS portfolio_shares (owner_user_id TEXT NOT NULL, viewer_user_id TEXT NOT NULL, can_chart INTEGER NOT NULL DEFAULT 1, can_tax INTEGER NOT NULL DEFAULT 1, can_transactions INTEGER NOT NULL DEFAULT 1, can_export INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL DEFAULT (datetime('now')), PRIMARY KEY (owner_user_id, viewer_user_id));
         CREATE TABLE IF NOT EXISTS share_requests (owner_user_id TEXT NOT NULL, requester_user_id TEXT NOT NULL, can_chart INTEGER NOT NULL DEFAULT 1, can_tax INTEGER NOT NULL DEFAULT 1, can_transactions INTEGER NOT NULL DEFAULT 1, can_export INTEGER NOT NULL DEFAULT 1, created_at TEXT NOT NULL DEFAULT (datetime('now')), PRIMARY KEY (owner_user_id, requester_user_id));"
    ).map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare("PRAGMA table_info(portfolio_shares);").map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    for col in ["can_chart", "can_tax", "can_transactions", "can_export"] {
        if !cols.iter().any(|c| c == col) { let _ = conn.execute(&format!("ALTER TABLE portfolio_shares ADD COLUMN {col} INTEGER NOT NULL DEFAULT 1;"), []); }
    }
    Ok(())
}
fn map_share_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ShareGrantDto> {
    let raw_dt: String = r.get(6)?;
    Ok(ShareGrantDto {
        user_id: r.get(0)?, display_name: r.get(1)?,
        scopes: ShareScopes { can_chart: r.get::<_, i64>(2)? != 0, can_tax: r.get::<_, i64>(3)? != 0, can_transactions: r.get::<_, i64>(4)? != 0, can_export: r.get::<_, i64>(5)? != 0 },
        granted_at: crate::utils::utc_db_to_iso(&raw_dt),
    })
}

pub fn upsert_portfolio_share(conn: &Connection, owner_id: &str, viewer_id: &str, sc: ShareScopes) -> Result<(), String> {
    let (owner, viewer) = (normalize_user_id(owner_id)?, normalize_user_id(viewer_id)?);
    if owner == viewer { return Err("You already own your portfolio".into()); }
    let exists: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE user_id = ?1", params![viewer], |r| r.get(0)).unwrap_or(0);
    if exists == 0 { return Err(format!("User '@{viewer}' does not exist")); }
    conn.execute(
        "INSERT INTO portfolio_shares (owner_user_id, viewer_user_id, can_chart, can_tax, can_transactions, can_export) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(owner_user_id, viewer_user_id) DO UPDATE SET can_chart=excluded.can_chart, can_tax=excluded.can_tax, can_transactions=excluded.can_transactions, can_export=excluded.can_export",
        params![owner, viewer, sc.can_chart as i64, sc.can_tax as i64, sc.can_transactions as i64, sc.can_export as i64],
    ).map_err(|e| e.to_string())?;
    let _ = conn.execute("DELETE FROM share_requests WHERE owner_user_id = ?1 AND requester_user_id = ?2", params![owner, viewer]);
    Ok(())
}

pub fn revoke_portfolio_share(conn: &Connection, owner_id: &str, viewer_id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM portfolio_shares WHERE owner_user_id = ?1 AND viewer_user_id = ?2", params![normalize_user_id(owner_id)?, normalize_user_id(viewer_id)?]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_shared_portfolio_access(conn: &Connection, owner_id: &str, viewer_id: &str) -> Result<(String, ShareScopes), String> {
    let rec: Option<(String, ShareScopes)> = conn.query_row(
        "SELECT u.portfolio_key_hex, s.can_chart, s.can_tax, s.can_transactions, s.can_export FROM portfolio_shares s JOIN users u ON u.user_id = s.owner_user_id WHERE s.owner_user_id = ?1 AND s.viewer_user_id = ?2",
        params![normalize_user_id(owner_id)?, normalize_user_id(viewer_id)?],

        |r| Ok((r.get(0)?, ShareScopes { can_chart: r.get::<_, i64>(1)? != 0, can_tax: r.get::<_, i64>(2)? != 0, can_transactions: r.get::<_, i64>(3)? != 0, can_export: r.get::<_, i64>(4)? != 0 })),
    ).optional().map_err(|e| e.to_string())?;
    let (key, sc) = rec.ok_or_else(|| "Read-only access denied or revoked".to_string())?;
    if key.len() != 64 { return Err("Owner vault has not initialized a shareable recovery key yet".into()); }
    Ok((key, sc))
}
pub fn list_outgoing_shares(conn: &Connection, owner_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let mut stmt = conn.prepare("SELECT s.viewer_user_id, u.display_name, s.can_chart, s.can_tax, s.can_transactions, s.can_export, s.created_at FROM portfolio_shares s JOIN users u ON u.user_id = s.viewer_user_id WHERE s.owner_user_id = ?1 ORDER BY s.created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![normalize_user_id(owner_id)?], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn list_incoming_shares(conn: &Connection, viewer_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let mut stmt = conn.prepare("SELECT s.owner_user_id, u.display_name, s.can_chart, s.can_tax, s.can_transactions, s.can_export, s.created_at FROM portfolio_shares s JOIN users u ON u.user_id = s.owner_user_id WHERE s.viewer_user_id = ?1 ORDER BY u.user_id ASC").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![normalize_user_id(viewer_id)?], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn search_users_for_sharing(conn: &Connection, caller_id: &str, query: &str, mode: &str) -> Result<Vec<ShareCandidateDto>, String> {
    let (caller, q) = (normalize_user_id(caller_id)?, query.trim().to_lowercase());
    if q.chars().count() < 2 { return Ok(Vec::new()); }
    let sql = if mode == "request" {
        "SELECT u.user_id, u.display_name FROM users u WHERE u.user_id != ?1 AND NOT EXISTS (SELECT 1 FROM portfolio_shares s WHERE s.owner_user_id = u.user_id AND s.viewer_user_id = ?1) AND NOT EXISTS (SELECT 1 FROM share_requests r WHERE r.owner_user_id = u.user_id AND r.requester_user_id = ?1) AND (?2 = '' OR LOWER(u.user_id) LIKE ?3 OR LOWER(u.display_name) LIKE ?3) ORDER BY u.user_id ASC LIMIT 10"
    } else {
        "SELECT u.user_id, u.display_name FROM users u WHERE u.user_id != ?1 AND NOT EXISTS (SELECT 1 FROM portfolio_shares s WHERE s.owner_user_id = ?1 AND s.viewer_user_id = u.user_id) AND (?2 = '' OR LOWER(u.user_id) LIKE ?3 OR LOWER(u.display_name) LIKE ?3) ORDER BY u.user_id ASC LIMIT 10"
    };
    let limit = crate::auth::config::AuthModuleConfig::load().max_share_search_results as i64;
    let sql_limited = sql.replace("LIMIT 10", &format!("LIMIT {limit}"));
    let mut stmt = conn.prepare(&sql_limited).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![caller, q, format!("%{q}%")], |r| Ok(ShareCandidateDto { user_id: r.get(0)?, display_name: r.get(1)? })).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn create_share_request(conn: &Connection, req_id: &str, own_id: &str, sc: ShareScopes) -> Result<(), String> {
    let (req, own) = (normalize_user_id(req_id)?, normalize_user_id(own_id)?);
    if req == own { return Err("You already own your portfolio".into()); }
    if conn.query_row("SELECT COUNT(*) FROM users WHERE user_id = ?1", params![own], |r| r.get::<_, i64>(0)).unwrap_or(0) == 0 { return Err(format!("User '@{own}' does not exist")); }
    if conn.query_row("SELECT COUNT(*) FROM portfolio_shares WHERE owner_user_id = ?1 AND viewer_user_id = ?2", params![own, req], |r| r.get::<_, i64>(0)).unwrap_or(0) > 0 { return Err(format!("You already have access to '@{own}'")); }
    conn.execute("INSERT INTO share_requests (owner_user_id, requester_user_id, can_chart, can_tax, can_transactions, can_export) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(owner_user_id, requester_user_id) DO UPDATE SET can_chart=excluded.can_chart, can_tax=excluded.can_tax, can_transactions=excluded.can_transactions, can_export=excluded.can_export, created_at=datetime('now')", params![own, req, sc.can_chart as i64, sc.can_tax as i64, sc.can_transactions as i64, sc.can_export as i64]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_incoming_requests(conn: &Connection, owner_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let mut stmt = conn.prepare("SELECT r.requester_user_id, u.display_name, r.can_chart, r.can_tax, r.can_transactions, r.can_export, r.created_at FROM share_requests r JOIN users u ON u.user_id = r.requester_user_id WHERE r.owner_user_id = ?1 ORDER BY r.created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![normalize_user_id(owner_id)?], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn list_outgoing_requests(conn: &Connection, req_id: &str) -> Result<Vec<ShareGrantDto>, String> {
    let mut stmt = conn.prepare("SELECT r.owner_user_id, u.display_name, r.can_chart, r.can_tax, r.can_transactions, r.can_export, r.created_at FROM share_requests r JOIN users u ON u.user_id = r.owner_user_id WHERE r.requester_user_id = ?1 ORDER BY r.created_at DESC").map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![normalize_user_id(req_id)?], map_share_row).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn decline_or_cancel_request(conn: &Connection, owner_id: &str, req_id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM share_requests WHERE owner_user_id = ?1 AND requester_user_id = ?2", params![normalize_user_id(owner_id)?, normalize_user_id(req_id)?]).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn has_shared_access(conn: &Connection, owner_id: &str, viewer_id: &str) -> bool {
    get_shared_portfolio_access(conn, owner_id, viewer_id).is_ok()
}
