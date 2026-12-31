-- migrations/001_schema.sql
-- Hardened SQLite schema for AMFI Mutual Fund NAV Tracker.
-- Runtime connection PRAGMAs (WAL mode, busy_timeout, foreign_keys) are applied in `nav_repo::init_db`.

CREATE TABLE IF NOT EXISTS schemes (
    scheme_code       INTEGER PRIMARY KEY,
    isin_growth       TEXT NOT NULL DEFAULT '',
    isin_reinv        TEXT NOT NULL DEFAULT '',
    scheme_name       TEXT NOT NULL,
    plan              TEXT NOT NULL DEFAULT '',
    option            TEXT NOT NULL DEFAULT '',
    amc_id            INTEGER NOT NULL DEFAULT 0,
    amc_name          TEXT NOT NULL DEFAULT '',
    category          TEXT NOT NULL DEFAULT 'Other',
    raw_category      TEXT NOT NULL DEFAULT '',
    raw_json          TEXT NOT NULL DEFAULT '{}',
    status            TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'closed', 'reactivated')),
    status_updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at        TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_schemes_name     ON schemes(scheme_name);
CREATE INDEX IF NOT EXISTS idx_schemes_plan     ON schemes(plan) WHERE plan != '';
CREATE INDEX IF NOT EXISTS idx_schemes_option   ON schemes(option) WHERE option != '';
CREATE INDEX IF NOT EXISTS idx_schemes_amc_id   ON schemes(amc_id);
CREATE INDEX IF NOT EXISTS idx_schemes_amc      ON schemes(amc_name);
CREATE INDEX IF NOT EXISTS idx_schemes_category ON schemes(category);
CREATE INDEX IF NOT EXISTS idx_schemes_status   ON schemes(status);
CREATE INDEX IF NOT EXISTS idx_schemes_isin1    ON schemes(isin_growth) WHERE isin_growth != '';
CREATE INDEX IF NOT EXISTS idx_schemes_isin2    ON schemes(isin_reinv)  WHERE isin_reinv  != '';

-- Clustered WITHOUT ROWID table eliminates secondary index overhead and speeds up date-range scans
CREATE TABLE IF NOT EXISTS nav_history (
    scheme_code       INTEGER NOT NULL,
    nav_date          TEXT NOT NULL,
    nav               REAL NOT NULL CHECK (nav > 0.0),
    repurchase_price  REAL,
    sale_price        REAL,
    PRIMARY KEY (scheme_code, nav_date),
    FOREIGN KEY (scheme_code) REFERENCES schemes(scheme_code) ON DELETE CASCADE
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_nav_history_date ON nav_history(nav_date);

-- Zero-storage convenience view for querying NAV history by ISIN or scheme details
CREATE VIEW IF NOT EXISTS v_nav_by_isin AS
SELECT
    s.isin_growth AS isin,
    s.isin_reinv,
    s.scheme_code,
    s.scheme_name,
    s.plan,
    s.option,
    s.amc_name,
    s.category,
    s.status,
    h.nav_date,
    h.nav,
    h.repurchase_price,
    h.sale_price
FROM nav_history h
JOIN schemes s ON s.scheme_code = h.scheme_code;

-- Audit log recording every startup, scheduled IST, and manual backfill execution
CREATE TABLE IF NOT EXISTS sync_runs (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    trigger_type      TEXT NOT NULL,
    from_date         TEXT,
    to_date           TEXT,
    rows_parsed       INTEGER NOT NULL DEFAULT 0,
    rows_inserted     INTEGER NOT NULL DEFAULT 0,
    rows_updated      INTEGER NOT NULL DEFAULT 0,
    status            TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'success', 'failed')),
    error_message     TEXT,
    started_at        TEXT NOT NULL DEFAULT (datetime('now')),
    finished_at       TEXT
);

CREATE INDEX IF NOT EXISTS idx_sync_runs_started ON sync_runs(started_at DESC);

CREATE TABLE IF NOT EXISTS scheme_isin_links (
    isin              TEXT NOT NULL,
    scheme_code       INTEGER NOT NULL,
    priority          INTEGER NOT NULL DEFAULT 0,
    status            TEXT NOT NULL DEFAULT 'confirmed' CHECK (status IN ('confirmed', 'pending_review', 'ignored')),
    reason            TEXT NOT NULL DEFAULT '',
    ai_hint_json      TEXT NOT NULL DEFAULT '',
    confirmed_by      TEXT NOT NULL DEFAULT '',
    updated_at        TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (isin, scheme_code),
    FOREIGN KEY (scheme_code) REFERENCES schemes(scheme_code) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_scheme_isin_links_status ON scheme_isin_links(status, isin);
