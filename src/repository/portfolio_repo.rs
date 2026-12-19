use rusqlite::{Connection, Result};

// `include_str!` reads the `.sql` file during `cargo build` and embeds it as a `&str`
const PORTFOLIO_SCHEMA: &str = include_str!("../../migrations/001_portfolio_init.sql");

// Call this once in `main.rs` right after opening `portfolio.db`
pub fn init_db(conn: &Connection) -> Result<()> {
    // `execute_batch` runs multiple SQL statements (PRAGMA + CREATE TABLE + CREATE INDEX) at once
    conn.execute_batch(PORTFOLIO_SCHEMA)
}
