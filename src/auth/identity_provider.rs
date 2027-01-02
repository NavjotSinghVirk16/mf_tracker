use crate::auth::{sharing::has_shared_access, users::{get_user_profile, normalize_user_id}};
use crate::state::{IdentityProvider, VaultProvider};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};

pub struct SqliteIdentityProvider {
    pub auth_db: Arc<Mutex<Connection>>,
}

impl IdentityProvider for SqliteIdentityProvider {
    fn get_user_contact(&self, user_id: &str) -> (String, String) {
        self.auth_db
            .lock()
            .ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| (p.display_name, p.email))
            .unwrap_or_default()
    }

    fn get_user_hitl_level(&self, user_id: &str) -> String {
        self.auth_db
            .lock()
            .ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| p.hitl_reversal_level)
            .unwrap_or_else(|| crate::auth::config::AuthModuleConfig::load().default_hitl_reversal_level)
    }

    fn get_user_return_modes(&self, user_id: &str) -> (String, String) {
        self.auth_db
            .lock()
            .ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| (p.short_horizon_return_mode, p.zoom_return_mode))
            .unwrap_or_else(|| ("simple_under_1y".into(), "keep_portfolio_mode".into()))
    }

    fn get_user_sec_112a_buffer(&self, user_id: &str) -> f64 {
        self.auth_db.lock().ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| p.sec_112a_buffer.max(0.0))
            .unwrap_or(0.0)
    }

    fn get_user_gemini_key(&self, user_id: &str) -> Option<String> {
        let c = self.auth_db.lock().ok()?;
        crate::auth::users::repository::users::get_user_gemini_api_key(&c, user_id)
    }

    fn can_request_daily_cas(&self, user_id: &str) -> bool {
        self.auth_db.lock().ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| p.role == "admin" || p.allow_daily_cas_requests)
            .unwrap_or(false)
    }

    fn is_zero_knowledge_user(&self, user_id: &str) -> bool {
        self.auth_db.lock().ok()
            .and_then(|c| get_user_profile(&c, user_id).ok())
            .map(|p| p.zero_knowledge_mode)
            .unwrap_or(false)
    }

    fn can_receive_live_event(&self, listener_user_id: &str, target_owner_id: &str) -> bool {
        let Ok(c) = self.auth_db.lock() else { return false };
        let live_on = get_user_profile(&c, listener_user_id)
            .map(|p| p.live_updates_enabled)
            .unwrap_or(true);
        if !live_on { return false; }
        if target_owner_id.is_empty() || target_owner_id == listener_user_id { return true; }
        has_shared_access(&c, target_owner_id, listener_user_id)
    }

    fn open_user_vault(&self, user_id: &str, vault: &dyn VaultProvider) -> Result<Connection, String> {
        let uid = normalize_user_id(user_id)?;
        let hex_key: String = {
            let c = self.auth_db.lock().map_err(|_| "Auth DB lock poisoned".to_string())?;
            c.query_row("SELECT portfolio_key_hex FROM users WHERE user_id = ?1", [&uid], |r| r.get(0))
                .map_err(|_| format!("User '{uid}' not found"))?
        };
        if hex_key.len() != 64 {
            return Err("User vault recovery key not initialized; user must log in once.".into());
        }
        vault.init_vault(&uid, &hex_key)
    }
}
