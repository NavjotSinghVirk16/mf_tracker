use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use rand::{RngCore, rngs::OsRng};
use rusqlite::Connection;

const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60); // 12 hours

#[derive(Clone)]
pub struct SessionEntry {
    pub user_id: String,
    pub portfolio_db: Arc<Mutex<Connection>>,
    pub expires_at: Instant,
}

#[derive(Clone)]
pub struct AppState {
    pub data_dir: PathBuf,
    pub nav_db: Arc<Mutex<Connection>>,
    pub auth_db: Arc<Mutex<Connection>>,
    /// Active sessions keyed by random 64-hex bearer/cookie token.
    /// Dropping a session drops its `Arc<Mutex<Connection>>` when no other sessions remain.
    pub sessions: Arc<RwLock<HashMap<String, SessionEntry>>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, nav_db: Connection, auth_db: Connection) -> Self {
        Self {
            data_dir,
            nav_db: Arc::new(Mutex::new(nav_db)),
            auth_db: Arc::new(Mutex::new(auth_db)),
            sessions: Arc::new(RwLock::new(HashMap::new())),
        }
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
            expires_at: Instant::now() + SESSION_TTL,
        };

        let mut map = self.sessions.write().expect("Session RwLock poisoned");
        map.retain(|_, v| v.expires_at > Instant::now());
        map.insert(token.clone(), entry);

        token
    }

    /// Looks up a valid, non-expired session by token and slides its expiration window.
    pub fn get_session(&self, token: &str) -> Option<(String, Arc<Mutex<Connection>>)> {
        let mut map = self.sessions.write().ok()?;
        let entry = map.get_mut(token)?;
        if entry.expires_at <= Instant::now() {
            map.remove(token);
            return None;
        }
        entry.expires_at = Instant::now() + SESSION_TTL;
        Some((entry.user_id.clone(), entry.portfolio_db.clone()))
    }

    /// Revokes a session token (dropping its unlocked SQLCipher `Connection` handle).
    pub fn remove_session(&self, token: &str) {
        if let Ok(mut map) = self.sessions.write() {
            map.remove(token);
        }
    }

    /// Revokes all active sessions for `user_id` except `keep_token`
    /// (used when changing password so old sessions cannot hold stale state).
    pub fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) {
        if let Ok(mut map) = self.sessions.write() {
            map.retain(|tok, entry| entry.user_id != user_id || tok == keep_token);
        }
    }
}
