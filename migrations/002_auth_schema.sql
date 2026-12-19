-- migrations/002_auth_schema.sql
-- Stored inside the SQLCipher-encrypted `auth.db` (unlocked at startup via ADMIN_USER / ADMIN_PASSWORD).

CREATE TABLE IF NOT EXISTS users (
    user_id         TEXT PRIMARY KEY,
    password_hash   TEXT NOT NULL,
    db_salt_hex     TEXT NOT NULL,
    created_at      TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at      TEXT NOT NULL DEFAULT (datetime('now'))
);
