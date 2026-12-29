use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rand::{RngCore, rngs::OsRng};
use rusqlite::Connection;
use tokio::sync::broadcast;
use tracing::{info, trace, warn};

pub use crate::auth::{
    AdminUser, AuthenticatedUser, ErrorResponse, OwnerWriteGuard, PortfolioViewer, ShareScopes,
    open_encrypted_db,
};
use crate::nav_sync::SyncCoordinator;
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone)]
pub struct ResolvedSchemeInfo {
    pub scheme_code: i64,
    pub amc_name: String,
    pub category: String,
    pub canonical_name: String,
}

#[derive(Debug, Clone, Copy)]
pub struct NavSnapshotInfo {
    pub latest_nav: f64,
    pub prev_nav: f64,
}

pub trait NavProvider: Send + Sync {
    fn resolve_scheme_by_isin(&self, isin: &str) -> Result<Option<ResolvedSchemeInfo>, String>;
    fn get_nav_snapshots(
        &self,
        codes: &[i64],
        isins: &[String],
    ) -> Result<
        (
            HashMap<i64, NavSnapshotInfo>,
            HashMap<String, NavSnapshotInfo>,
        ),
        String,
    >;
    fn get_full_nav_histories(
        &self,
        items: &[(String, Option<i64>)],
    ) -> Result<HashMap<String, BTreeMap<NaiveDate, f64>>, String>;
}

#[derive(Debug, Clone, Default)]
pub struct CasPdfImportStats {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

#[derive(Debug, Clone, Default)]
pub struct UserCasCredentials {
    pub email: String,
    pub pan: String,
    pub pdf_password: String,
}

pub trait IdentityProvider: Send + Sync {
    fn get_user_contact(&self, user_id: &str) -> (String, String);
    fn can_receive_live_event(&self, listener_user_id: &str, target_owner_id: &str) -> bool;
    fn open_user_vault(
        &self,
        user_id: &str,
        vault: &dyn VaultProvider,
    ) -> Result<Connection, String>;
}

pub trait CasIngestProvider: Send + Sync {
    fn import_pdf_for_user(
        &self,
        state: &AppState,
        user_id: &str,
        file_name: &str,
        pdf_bytes: &[u8],
        pdf_password: Option<&str>,
    ) -> Result<CasPdfImportStats, String>;
}

pub trait PortfolioMaintenanceProvider: Send + Sync {
    fn relink_schemes(
        &self,
        state: &AppState,
        port_db: &Arc<Mutex<Connection>>,
    ) -> Result<usize, String>;
}

pub trait CamsAutomationProvider: Send + Sync {
    fn get_cas_credentials(&self, user_id: &str) -> Result<UserCasCredentials, String>;
    fn sync_user_inbox(
        &self,
        state: &AppState,
        user_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<usize, String>> + Send>>;
}

fn session_ttl() -> Duration {
    let hrs = crate::auth::config::AuthModuleConfig::load()
        .session_ttl_hours
        .max(1);
    Duration::from_secs(hrs * 3600)
}

#[derive(Clone)]
pub struct SessionEntry {
    pub user_id: String,
    pub portfolio_db: Arc<Mutex<Connection>>,
    pub shared_dbs: HashMap<String, Arc<Mutex<Connection>>>,
    pub expires_at: Instant,
}

pub type LogReloadFn = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

pub trait VaultProvider: Send + Sync {
    fn init_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String>;
    fn open_readonly_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String>;
    fn vault_size_and_delete(&self, user_id: &str, delete: bool) -> u64;
}

#[derive(Clone)]
pub struct AppState {
    pub data_dir: PathBuf,
    pub nav_db_path: PathBuf,
    pub nav_db: Arc<Mutex<Connection>>,
    pub auth_db: Arc<Mutex<Connection>>,
    pub sync_coordinator: SyncCoordinator,
    pub nav_events_tx: broadcast::Sender<String>,
    pub startup_ready: Arc<AtomicBool>,
    pub log_reload_fn: Option<LogReloadFn>,
    pub active_log_filter: Arc<RwLock<String>>,
    pub vault_provider: Option<Arc<dyn VaultProvider>>,
    pub nav_provider: Option<Arc<dyn NavProvider>>,
    pub identity_provider: Option<Arc<dyn IdentityProvider>>,
    pub cas_ingest_provider: Option<Arc<dyn CasIngestProvider>>,
    pub portfolio_maint_provider: Option<Arc<dyn PortfolioMaintenanceProvider>>,
    pub cams_auto_provider: Option<Arc<dyn CamsAutomationProvider>>,
    /// Active sessions keyed by random 64-hex bearer/cookie token.
    /// Dropping a session drops its `Arc<Mutex<Connection>>` when no other sessions remain.
    pub sessions: Arc<RwLock<HashMap<String, SessionEntry>>>,
}

impl AppState {
    pub fn new(
        data_dir: PathBuf,
        nav_db_path: PathBuf,
        nav_db: Connection,
        auth_db: Connection,
    ) -> Self {
        let nav_arc = Arc::new(Mutex::new(nav_db));
        let (nav_events_tx, _) = broadcast::channel(32);
        let has_navs = nav_arc
            .lock()
            .ok()
            .and_then(|c| c.query_row("SELECT COUNT(*) FROM nav_history LIMIT 1", [], |r| r.get::<_, i64>(0)).ok())
            .unwrap_or(0)
            > 0;
        let sync_coordinator =
            SyncCoordinator::new_with_events(nav_arc.clone(), nav_events_tx.clone());
        let startup_ready = Arc::new(AtomicBool::new(has_navs));

        let initial_filter = crate::admin_ops::config::AdminOpsConfig::load().default_log_filter;
        Self {
            data_dir,
            nav_db_path,
            nav_db: nav_arc,
            auth_db: Arc::new(Mutex::new(auth_db)),
            sync_coordinator,
            nav_events_tx,
            startup_ready,
            log_reload_fn: None,
            active_log_filter: Arc::new(RwLock::new(initial_filter)),
            vault_provider: None,
            nav_provider: None,
            identity_provider: None,
            cas_ingest_provider: None,
            portfolio_maint_provider: None,
            cams_auto_provider: None,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn with_cas_ingest_provider(mut self, p: Arc<dyn CasIngestProvider>) -> Self { self.cas_ingest_provider = Some(p); self }
    pub fn with_portfolio_maint_provider(mut self, p: Arc<dyn PortfolioMaintenanceProvider>) -> Self { self.portfolio_maint_provider = Some(p); self }
    pub fn with_cams_auto_provider(mut self, p: Arc<dyn CamsAutomationProvider>) -> Self { self.cams_auto_provider = Some(p); self }

    pub fn with_log_reloader(mut self, reload_fn: LogReloadFn) -> Self {
        self.log_reload_fn = Some(reload_fn);
        self
    }

    pub fn with_vault_provider(mut self, provider: Arc<dyn VaultProvider>) -> Self {
        self.vault_provider = Some(provider);
        self
    }

    pub fn with_nav_provider(mut self, provider: Arc<dyn NavProvider>) -> Self {
        self.nav_provider = Some(provider);
        self
    }

    pub fn nav(&self) -> Result<&dyn NavProvider, String> {
        self.nav_provider
            .as_deref()
            .ok_or_else(|| "NavProvider not configured on AppState".to_string())
    }

    pub fn with_identity_provider(mut self, provider: Arc<dyn IdentityProvider>) -> Self {
        self.identity_provider = Some(provider);
        self
    }

    pub fn vault(&self) -> Result<&dyn VaultProvider, String> {
        self.vault_provider
            .as_deref()
            .ok_or_else(|| "VaultProvider not configured on AppState".to_string())
    }

    pub fn set_log_filter(&self, new_filter: &str) -> Result<String, String> {
        let trimmed = new_filter.trim();
        if trimmed.is_empty() {
            return Err("Log filter directive cannot be empty".to_string());
        }
        let reload = self
            .log_reload_fn
            .as_ref()
            .ok_or_else(|| "Runtime log reloader not initialized".to_string())?;
        reload(trimmed)?;
        if let Ok(mut guard) = self.active_log_filter.write() {
            *guard = trimmed.to_string();
        }
        info!(filter = %trimmed, "Updated runtime RUST_LOG filter");
        Ok(trimmed.to_string())
    }
    pub fn open_readonly_nav(&self) -> Result<Connection, String> {
        trace!(path = ?self.nav_db_path, "Opening read-only WAL connection to amfi_nav.db");
        crate::nav_sync::open_readonly_nav_db(&self.nav_db_path)
            .map_err(|e| format!("Failed opening read-only NAV DB: {}", e))
    }

    pub fn is_startup_ready(&self) -> bool {
        self.startup_ready.load(Ordering::Acquire)
    }

    /// Creates a new session for `user_id` with an unlocked SQLCipher `Connection`
    /// and returns the random 64-char hex session token.
    pub fn create_session(&self, user_id: String, portfolio_conn: Connection) -> String {
        let mut token_bytes = [0u8; 32];
        OsRng.fill_bytes(&mut token_bytes);
        let token = hex::encode(token_bytes);

        let entry = SessionEntry {
            user_id,
            portfolio_db: Arc::new(Mutex::new(portfolio_conn)),
            shared_dbs: HashMap::new(),
            expires_at: Instant::now() + session_ttl(),
        };

        let uid_log = entry.user_id.clone();
        let mut map = self.sessions.write().expect("Session RwLock poisoned");
        let before = map.len();
        map.retain(|_, v| v.expires_at > Instant::now());
        let pruned = before.saturating_sub(map.len());
        map.insert(token.clone(), entry);
        info!(user_id = %uid_log, active_sessions = map.len(), pruned_expired = pruned, "Created unlocked vault session");

        token
    }

    /// Looks up a valid, non-expired session by token and slides its expiration window.
    pub fn get_session(&self, token: &str) -> Option<(String, Arc<Mutex<Connection>>)> {
        let mut map = self.sessions.write().ok()?;
        let entry = map.get_mut(token)?;
        if entry.expires_at <= Instant::now() {
            let expired_uid = entry.user_id.clone();
            map.remove(token);
            warn!(user_id = %expired_uid, "Session expired; evicted unlocked portfolio DB");
            return None;
        }
        entry.expires_at = Instant::now() + session_ttl();
        trace!(user_id = %entry.user_id, "Validated session and extended TTL");
        Some((entry.user_id.clone(), entry.portfolio_db.clone()))
    }

    /// Revokes a session token (dropping its unlocked SQLCipher `Connection` handle).
    pub fn remove_session(&self, token: &str) {
        if let Ok(mut map) = self.sessions.write() {
            if let Some(removed) = map.remove(token) {
                info!(user_id = %removed.user_id, "Session revoked and portfolio DB locked");
            }
        }
    }

    /// Revokes all active sessions for `user_id` except `keep_token`
    /// (used when changing password so old sessions cannot hold stale state).
    pub fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) {
        if let Ok(mut map) = self.sessions.write() {
            map.retain(|tok, entry| entry.user_id != user_id || tok == keep_token);
        }
    }

    pub fn get_cached_shared_db(
        &self,
        token: &str,
        owner_id: &str,
    ) -> Option<Arc<Mutex<Connection>>> {
        let map = self.sessions.read().ok()?;
        map.get(token)?.shared_dbs.get(owner_id).cloned()
    }

    pub fn cache_shared_db(
        &self,
        token: &str,
        owner_id: String,
        conn: Connection,
    ) -> Arc<Mutex<Connection>> {
        let arc = Arc::new(Mutex::new(conn));
        if let Ok(mut map) = self.sessions.write() {
            if let Some(entry) = map.get_mut(token) {
                entry.shared_dbs.insert(owner_id, arc.clone());
            }
        }
        arc
    }

    pub fn evict_shared_access(&self, owner_id: &str, viewer_id: &str) {
        if let Ok(mut map) = self.sessions.write() {
            for entry in map.values_mut() {
                if entry.user_id == viewer_id {
                    entry.shared_dbs.remove(owner_id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_state_shares_nav_db_with_sync_coordinator_and_manages_sessions() {
        let nav_conn = crate::nav_sync::init_db(":memory:").unwrap();

        let auth_conn = Connection::open_in_memory().unwrap();
        let state = AppState::new(
            PathBuf::from("/tmp/mf_test"),
            PathBuf::from("/tmp/mf_test/amfi_nav.db"),
            nav_conn,
            auth_conn,
        );

        assert!(Arc::ptr_eq(&state.nav_db, &state.sync_coordinator.nav_db));

        let port_conn = Connection::open_in_memory().unwrap();
        let token = state.create_session("navjot".to_string(), port_conn);
        assert_eq!(token.len(), 64);

        let (uid, _) = state.get_session(&token).expect("Session should exist");
        assert_eq!(uid, "navjot");

        state.remove_session(&token);
        assert!(state.get_session(&token).is_none());
    }

    #[test]
    fn test_startup_ready_tracks_existing_nav_history() {
        let empty_nav = crate::nav_sync::init_db(":memory:").unwrap();
        let st_empty = AppState::new(
            PathBuf::from("/tmp/mf_ready_1"),
            PathBuf::from("/tmp/mf_ready_1/n.db"),
            empty_nav,
            Connection::open_in_memory().unwrap(),
        );
        assert!(!st_empty.is_startup_ready());

        let mut seeded_nav = crate::nav_sync::init_db(":memory:").unwrap();
        crate::nav_sync::upsert_nav_batch(
            &mut seeded_nav,
            &[(122639, "INF879O01027".into(), String::new(), "PPFAS".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into())],
            &[(122639, "2026-12-20".into(), 96.44, None, None)],
        ).unwrap();
        let st_seeded = AppState::new(
            PathBuf::from("/tmp/mf_ready_2"),
            PathBuf::from("/tmp/mf_ready_2/n.db"),
            seeded_nav,
            Connection::open_in_memory().unwrap(),
        );
        assert!(st_seeded.is_startup_ready());
    }
}
