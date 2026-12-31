-- migrations/003_portfolio_schema.sql
-- Stored inside each user's SQLCipher-encrypted `users/portfolio_<user_id>.db`.
-- Designed for idempotent, out-of-order CAMS/KFintech CAS PDF imports.

CREATE TABLE IF NOT EXISTS cas_imports (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    file_name           TEXT NOT NULL DEFAULT '',
    investor_name       TEXT NOT NULL DEFAULT '',
    investor_email      TEXT NOT NULL DEFAULT '',
    investor_pan        TEXT NOT NULL DEFAULT '',
    statement_from      TEXT NOT NULL,
    statement_to        TEXT NOT NULL,
    file_hash           TEXT NOT NULL,
    inserted_count      INTEGER NOT NULL DEFAULT 0,
    skipped_count       INTEGER NOT NULL DEFAULT 0,
    imported_at         TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_cas_imports_period ON cas_imports(statement_from, statement_to);

CREATE TABLE IF NOT EXISTS folios (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    folio_no            TEXT NOT NULL,
    amc_id              INTEGER NOT NULL DEFAULT 0,
    amc_name            TEXT NOT NULL DEFAULT '',
    registrar           TEXT NOT NULL DEFAULT '',
    investor_name       TEXT NOT NULL DEFAULT '',
    pan                 TEXT NOT NULL DEFAULT '',
    kyc_status          TEXT NOT NULL DEFAULT '',
    updated_at          TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE(folio_no, amc_id)
);

CREATE INDEX IF NOT EXISTS idx_folios_folio_no ON folios(folio_no);

CREATE TABLE IF NOT EXISTS transactions (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    folio_id            INTEGER NOT NULL,
    amc_id              INTEGER NOT NULL DEFAULT 0,
    isin                TEXT NOT NULL,
    scheme_code         INTEGER,
    fund_name           TEXT NOT NULL,
    category            TEXT NOT NULL DEFAULT 'Equity',
    tx_date             TEXT NOT NULL,
    tx_type             TEXT NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    units               REAL NOT NULL,
    nav                 REAL NOT NULL,
    gross_amount        REAL NOT NULL,
    stamp_duty          REAL NOT NULL DEFAULT 0.0,
    stt                 REAL NOT NULL DEFAULT 0.0,
    net_amount          REAL NOT NULL,
    balance_units       REAL,
    cas_import_id       INTEGER,
    tx_fingerprint      TEXT NOT NULL UNIQUE,
    reversed_tx_fingerprint TEXT,
    review_status       TEXT NOT NULL DEFAULT 'confirmed' CHECK (review_status IN ('confirmed', 'pending_review', 'hold')),
    review_reason       TEXT NOT NULL DEFAULT '',
    confidence_level    TEXT NOT NULL DEFAULT '',
    created_at          TEXT NOT NULL DEFAULT (datetime('now')),
    FOREIGN KEY (folio_id) REFERENCES folios(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_tx_isin        ON transactions(isin);
CREATE INDEX IF NOT EXISTS idx_tx_scheme_code ON transactions(scheme_code);
CREATE INDEX IF NOT EXISTS idx_tx_date        ON transactions(tx_date);
CREATE INDEX IF NOT EXISTS idx_tx_folio_date  ON transactions(folio_id, tx_date);

CREATE TABLE IF NOT EXISTS tx_review_snapshots (
    tx_id               INTEGER NOT NULL,
    page_no             INTEGER NOT NULL DEFAULT 1,
    image_mime          TEXT NOT NULL DEFAULT 'image/jpeg',
    image_blob          BLOB NOT NULL,
    created_at          TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (tx_id, page_no),
    FOREIGN KEY (tx_id) REFERENCES transactions(id) ON DELETE CASCADE
);
