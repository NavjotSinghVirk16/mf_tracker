-- Enable WAL mode for better concurrent read/write performance in SQLite
PRAGMA journal_mode = WAL;

-- Stores every buy, SIP, switch, and redemption parsed from a CAMS statement
CREATE TABLE IF NOT EXISTS transactions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    folio       TEXT NOT NULL,
    isin        TEXT NOT NULL,
    fund_name   TEXT NOT NULL,
    category    TEXT NOT NULL DEFAULT 'Equity',
    tx_date     TEXT NOT NULL,              -- Stored as ISO format: YYYY-MM-DD
    tx_type     TEXT NOT NULL,              -- Purchase, SIP, Redemption, Switch-In, Switch-Out
    units       REAL NOT NULL,              -- Positive for inflows, negative for outflows
    nav         REAL NOT NULL,
    amount      REAL NOT NULL,
    -- Prevents duplicate rows if you accidentally upload the same CAMS statement twice!
    UNIQUE(folio, isin, tx_date, tx_type, units, amount)
);

-- Index on ISIN and date so portfolio chart queries run fast
CREATE INDEX IF NOT EXISTS idx_tx_isin_date ON transactions(isin, tx_date);
