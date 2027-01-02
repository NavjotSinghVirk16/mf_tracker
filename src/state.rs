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
    open_encrypted_db, open_service_encrypted_db,
};
pub use crate::config_loader::{
    ConfigEnvParse, ConfigFieldSchema, ModuleConfigSchema, ModuleSchemaSpec, build_rich_module_json,
    default_module_json, generate_sample_env, list_registered_schemas, load_module_config,
    reconcile_all_configs, resolve_config_dir, sync_static_dir_on_boot,
};
use crate::nav_sync::SyncCoordinator;
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone)]
pub struct ResolvedSchemeInfo {
    pub scheme_code: i64,
    pub amc_id: i64,
    pub amc_name: String,
    pub category: String,
    pub canonical_name: String,
}

#[derive(Debug, Clone)]
pub struct NavSnapshotInfo {
    pub latest_nav: f64,
    pub prev_nav: f64,
    pub latest_nav_date: Option<String>,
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
    fn compute_missing_nav_ranges(
        &self,
        _reqs: &[(String, Option<i64>, String)],
        _today: NaiveDate,
    ) -> Result<Vec<(NaiveDate, NaiveDate)>, String> {
        Ok(Vec::new())
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiKeySource {
    UserKey,
    ServerFallback,
    None,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AiStatusInfo {
    pub available: bool,
    pub source: AiKeySource,
    pub server_fallback_available: bool,
    pub model: String,
    pub copy_prompt_limit: usize,
}

pub trait AiProvider: Send + Sync {
    fn status_for_user(&self, state: &AppState, user_id: &str) -> AiStatusInfo;
    fn generate_structured_json(
        &self,
        state: &AppState,
        user_id: &str,
        prompt: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send>>;
}

pub trait IdentityProvider: Send + Sync {
    fn get_user_contact(&self, user_id: &str) -> (String, String);
    fn get_user_hitl_level(&self, _user_id: &str) -> String { "always".to_string() }
    fn get_user_return_modes(&self, _user_id: &str) -> (String, String) { ("simple_under_1y".into(), "keep_portfolio_mode".into()) }
    fn get_user_sec_112a_buffer(&self, _user_id: &str) -> f64 { crate::portfolio::config::PortfolioConfig::load().default_sec_112a_buffer.max(0.0) }
    fn get_user_gemini_key(&self, _user_id: &str) -> Option<String> { None }
    fn can_request_daily_cas(&self, _user_id: &str) -> bool { false }
    fn is_zero_knowledge_user(&self, _user_id: &str) -> bool { false }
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

    fn import_pdf_into_unlocked_vault(
        &self,
        _state: &AppState,
        _user_id: &str,
        _port_conn: &mut Connection,
        _file_name: &str,
        _pdf_bytes: &[u8],
        _pdf_password: Option<&str>,
    ) -> Result<CasPdfImportStats, String> {
        Ok(CasPdfImportStats::default())
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CasLedgerTx {
    pub folio_no: String,
    pub amc_id: i64,
    pub amc_name: String,
    pub registrar: String,
    pub investor_name: String,
    pub pan: String,
    pub kyc_status: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub tx_date: String,
    pub tx_type: String,
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
    pub balance_units: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingReviewTarget {
    pub tx_id: i64,
    pub folio_no: String,
    pub isin: String,
    pub tx_date: String,
    pub units: f64,
    pub gross_amount: f64,
    pub counterpart_tx_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CasImportBatchStats {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
    pub pending_review_count: usize,
    pub pending_targets: Vec<PendingReviewTarget>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CasIdentityMismatch {
    pub field_key: String,
    pub field: String,
    pub existing_value: String,
    pub cas_value: String,
    pub matches_prior_cas: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CasIdentityRuleDto {
    pub rule_key: String,
    pub pan: String,
    pub investor_name: String,
    pub investor_email: String,
    pub policy: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StagedCasGroupDto {
    pub rule_key: String,
    pub source: String,
    pub investor_name: String,
    pub investor_email: String,
    pub investor_pan: String,
    pub statement_from: String,
    pub statement_to: String,
    pub batch_count: usize,
    pub staged_tx_count: usize,
    pub file_names: Vec<String>,
    pub mismatches: Vec<CasIdentityMismatch>,
    pub updated_at: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CasUnreconciledHolding {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub calculated_units: f64,
    pub cas_printed_balance: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CasImportHistoryItem {
    pub id: i64,
    pub file_name: String,
    pub investor_name: String,
    pub investor_email: String,
    pub investor_pan: String,
    pub statement_from: String,
    pub statement_to: String,
    pub inserted_count: i64,
    pub skipped_count: i64,
    pub active_tx_count: i64,
    pub imported_at: String,
}

pub trait PortfolioLedgerProvider: Send + Sync {
    fn detect_identity_mismatches(
        &self,
        port_conn: &Connection,
        profile_name: &str,
        profile_email: &str,
        cas_name: &str,
        cas_email: &str,
        cas_pans: &[String],
    ) -> Vec<CasIdentityMismatch>;

    fn get_prior_units_and_cost(
        &self,
        port_conn: &Connection,
        folio_no: &str,
        isin: &str,
        before_date: &str,
    ) -> (f64, f64);

    fn import_cas_batch(
        &self,
        port_conn: &mut Connection,
        file_name: &str,
        investor_name: &str,
        investor_email: &str,
        statement_from: &str,
        statement_to: &str,
        raw_pdf_bytes: &[u8],
        transactions: &[CasLedgerTx],
        hitl_level: &str,
    ) -> Result<CasImportBatchStats, String>;

    fn find_unreconciled_holdings(
        &self,
        port_conn: &Connection,
        tolerance: f64,
    ) -> Result<Vec<CasUnreconciledHolding>, String>;

    fn list_cas_imports(
        &self,
        port_conn: &Connection,
        limit: usize,
    ) -> Result<Vec<CasImportHistoryItem>, String>;

    fn undo_cas_import(
        &self,
        port_conn: &mut Connection,
        import_id: i64,
    ) -> Result<(usize, String, String), String>;

    fn save_review_snapshot(
        &self,
        _port_conn: &Connection,
        _tx_id: i64,
        _page_no: usize,
        _mime: &str,
        _bytes: &[u8],
    ) -> Result<(), String> { Ok(()) }

    fn lookup_identity_policy(
        &self,
        _port_conn: &Connection,
        _cas_name: &str,
        _cas_email: &str,
        _cas_pans: &[String],
    ) -> (String, String) { (String::new(), "pending".into()) }

    fn stage_cas_batch(
        &self,
        _port_conn: &mut Connection,
        _source: &str,
        _file_name: &str,
        _investor_name: &str,
        _investor_email: &str,
        _investor_pan: &str,
        _statement_from: &str,
        _statement_to: &str,
        _raw_pdf_bytes: &[u8],
        _mismatches: &[CasIdentityMismatch],
        _transactions: &[CasLedgerTx],
    ) -> Result<StagedCasGroupDto, String> { Err("Staging not implemented".into()) }

    fn list_staged_cas_groups(&self, _port_conn: &Connection) -> Result<Vec<StagedCasGroupDto>, String> { Ok(Vec::new()) }

    fn resolve_staged_cas_group(
        &self,
        _port_conn: &mut Connection,
        _rule_key: &str,
        _action: &str,
        _remember_policy: Option<&str>,
        _hitl_level: &str,
    ) -> Result<Option<CasImportBatchStats>, String> { Ok(None) }

    fn list_cas_identity_rules(&self, _port_conn: &Connection) -> Result<Vec<CasIdentityRuleDto>, String> { Ok(Vec::new()) }

    fn upsert_cas_identity_rule(
        &self,
        _port_conn: &Connection,
        _rule_key: &str,
        _pan: &str,
        _investor_name: &str,
        _investor_email: &str,
        _policy: &str,
    ) -> Result<(), String> { Ok(()) }

    fn delete_cas_identity_rule(&self, _port_conn: &Connection, _rule_key: &str) -> Result<(), String> { Ok(()) }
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
    pub shutdown_tx: tokio::sync::watch::Sender<bool>,
    pub shutdown_rx: tokio::sync::watch::Receiver<bool>,
    pub startup_ready: Arc<AtomicBool>,
    pub log_reload_fn: Option<LogReloadFn>,
    pub active_log_filter: Arc<RwLock<String>>,
    pub vault_provider: Option<Arc<dyn VaultProvider>>,
    pub nav_provider: Option<Arc<dyn NavProvider>>,
    pub identity_provider: Option<Arc<dyn IdentityProvider>>,
    pub cas_ingest_provider: Option<Arc<dyn CasIngestProvider>>,
    pub portfolio_ledger_provider: Option<Arc<dyn PortfolioLedgerProvider>>,
    pub portfolio_maint_provider: Option<Arc<dyn PortfolioMaintenanceProvider>>,
    pub cams_auto_provider: Option<Arc<dyn CamsAutomationProvider>>,
    pub ai_provider: Option<Arc<dyn AiProvider>>,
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
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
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
            shutdown_tx,
            shutdown_rx,
            startup_ready,
            log_reload_fn: None,
            active_log_filter: Arc::new(RwLock::new(initial_filter)),
            vault_provider: None,
            nav_provider: None,
            identity_provider: None,
            cas_ingest_provider: None,
            portfolio_ledger_provider: None,
            portfolio_maint_provider: None,
            cams_auto_provider: None,
            ai_provider: None,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn with_cas_ingest_provider(mut self, p: Arc<dyn CasIngestProvider>) -> Self { self.cas_ingest_provider = Some(p); self }
    pub fn with_portfolio_ledger_provider(mut self, p: Arc<dyn PortfolioLedgerProvider>) -> Self { self.portfolio_ledger_provider = Some(p); self }
    pub fn with_portfolio_maint_provider(mut self, p: Arc<dyn PortfolioMaintenanceProvider>) -> Self { self.portfolio_maint_provider = Some(p); self }
    pub fn with_cams_auto_provider(mut self, p: Arc<dyn CamsAutomationProvider>) -> Self { self.cams_auto_provider = Some(p); self }
    pub fn with_ai_provider(mut self, p: Arc<dyn AiProvider>) -> Self { self.ai_provider = Some(p); self }

    pub fn portfolio_ledger(&self) -> Result<&dyn PortfolioLedgerProvider, String> {
        self.portfolio_ledger_provider
            .as_deref()
            .ok_or_else(|| "PortfolioLedgerProvider not configured on AppState".to_string())
    }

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

    pub fn unlocked_session_vaults(&self) -> Vec<(String, Arc<Mutex<Connection>>)> {
        let now = Instant::now();
        let Ok(map) = self.sessions.read() else { return Vec::new() };
        let mut seen = std::collections::HashSet::new();
        map.values()
            .filter(|e| e.expires_at > now && seen.insert(e.user_id.clone()))
            .map(|e| (e.user_id.clone(), e.portfolio_db.clone()))
            .collect()
    }

    pub fn subscribed_isin_counts(&self) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for (_, db_arc) in self.unlocked_session_vaults() {
            if let Ok(conn) = db_arc.lock()
                && let Ok(mut st) = conn.prepare("SELECT DISTINCT UPPER(TRIM(isin)) FROM transactions WHERE TRIM(isin) != ''")
                && let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0))
            {
                for isin in rows.flatten() { *counts.entry(isin).or_insert(0) += 1; }
            }
        }
        counts
    }

    pub fn ensure_scheme_nav_coverage(&self, reqs: Vec<(String, Option<i64>, String)>) {
        if reqs.is_empty() { return; }
        let Some(nav) = self.nav_provider.clone() else { return; };
        let today = SyncCoordinator::today_ist();
        let coord = self.sync_coordinator.clone();
        tokio::spawn(async move {
            let Ok(Ok(ranges)) = tokio::task::spawn_blocking(move || nav.compute_missing_nav_ranges(&reqs, today)).await else { return; };
            if !ranges.is_empty() {
                let _ = coord.run_queued_ranges("cas_coverage_backfill", ranges).await;
            }
        });
    }

    pub fn relink_all_unlocked_sessions(&self) -> usize {
        let Some(prov) = self.portfolio_maint_provider.clone() else { return 0 };
        let targets = self.unlocked_session_vaults();
        let mut total_updated = 0usize;
        for (uid, port_db) in targets {
            match prov.relink_schemes(self, &port_db) {
                Ok(n) => total_updated += n,
                Err(e) => warn!(user_id = %uid, error = %e, "Post-sync scheme relink failed for unlocked session"),
            }
        }
        if total_updated > 0 {
            info!(total_updated, "Relinked schemes across active unlocked sessions post-sync");
        }
        total_updated
    }
}

