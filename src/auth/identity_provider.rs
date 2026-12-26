use crate::auth::{sharing::repository::sharing::get_shared_portfolio_access, users::repository::users::get_user_profile};
use crate::state::IdentityProvider;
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

    fn can_receive_live_event(&self, listener_user_id: &str, target_owner_id: &str) -> bool {
        let Ok(c) = self.auth_db.lock() else { return false };
        let live_on = get_user_profile(&c, listener_user_id)
            .map(|p| p.live_updates_enabled)
            .unwrap_or(true);
        if !live_on { return false; }
        if target_owner_id.is_empty() || target_owner_id == listener_user_id { return true; }
        get_shared_portfolio_access(&c, target_owner_id, listener_user_id).is_ok()
    }
}
