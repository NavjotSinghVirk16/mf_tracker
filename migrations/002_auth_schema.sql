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
    created_at         TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at         TEXT NOT NULL DEFAULT (datetime('now'))
);
