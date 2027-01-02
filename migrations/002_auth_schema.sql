-- migrations/002_auth_schema.sql
-- Stored inside the SQLCipher-encrypted `auth.db` (unlocked at startup via ADMIN_USER / ADMIN_PASSWORD).

CREATE TABLE IF NOT EXISTS users (
    user_id            TEXT PRIMARY KEY,
    display_name       TEXT NOT NULL DEFAULT '',
    email              TEXT NOT NULL DEFAULT '',
    role               TEXT NOT NULL DEFAULT 'user' CHECK (role IN ('admin', 'user')),
    password_hash      TEXT NOT NULL,
    db_salt_hex        TEXT NOT NULL,
    portfolio_key_hex  TEXT NOT NULL DEFAULT '',
    zero_knowledge_mode INTEGER NOT NULL DEFAULT 0,
    allow_daily_cas_requests INTEGER NOT NULL DEFAULT 0,
    must_change_password INTEGER NOT NULL DEFAULT 0,
    password_changed_at TEXT NOT NULL DEFAULT (datetime('now')),
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at         TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS user_preferences (
    user_id                   TEXT PRIMARY KEY,
    live_updates_enabled      INTEGER NOT NULL DEFAULT 1,
    hitl_reversal_level       TEXT NOT NULL DEFAULT 'always',
    short_horizon_return_mode TEXT NOT NULL DEFAULT 'simple_under_1y',
    zoom_return_mode          TEXT NOT NULL DEFAULT 'keep_portfolio_mode',
    sec_112a_buffer           REAL NOT NULL DEFAULT 0.0,
    preferred_timezone        TEXT NOT NULL DEFAULT '',
    gemini_api_key            TEXT NOT NULL DEFAULT '',
    ai_features_json          TEXT NOT NULL DEFAULT '{}',
    updated_at                TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (user_id) REFERENCES users(user_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS user_password_history (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id            TEXT NOT NULL,
    password_hash      TEXT NOT NULL,
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (user_id) REFERENCES users(user_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_pw_hist_user ON user_password_history(user_id, id DESC);

CREATE TABLE IF NOT EXISTS portfolio_shares (
    owner_user_id      TEXT NOT NULL,
    viewer_user_id     TEXT NOT NULL,
    can_chart          INTEGER NOT NULL DEFAULT 1,
    can_tax            INTEGER NOT NULL DEFAULT 1,
    can_transactions   INTEGER NOT NULL DEFAULT 1,
    can_export         INTEGER NOT NULL DEFAULT 1,
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (owner_user_id, viewer_user_id),
    FOREIGN KEY (owner_user_id) REFERENCES users(user_id) ON DELETE CASCADE,
    FOREIGN KEY (viewer_user_id) REFERENCES users(user_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS share_requests (
    owner_user_id      TEXT NOT NULL,
    requester_user_id  TEXT NOT NULL,
    can_chart          INTEGER NOT NULL DEFAULT 1,
    can_tax            INTEGER NOT NULL DEFAULT 1,
    can_transactions   INTEGER NOT NULL DEFAULT 1,
    can_export         INTEGER NOT NULL DEFAULT 1,
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (owner_user_id, requester_user_id),
    FOREIGN KEY (owner_user_id) REFERENCES users(user_id) ON DELETE CASCADE,
    FOREIGN KEY (requester_user_id) REFERENCES users(user_id) ON DELETE CASCADE
);
