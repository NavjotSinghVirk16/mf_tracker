mod analytics;
pub mod config;
mod export;
mod ledger;
mod models;
mod routes;
mod vault;

pub use analytics::services::capital_gains::{calculate_capital_gains, calculate_capital_gains_with_options};
pub use analytics::services::dashboard::calculate_dashboard;
pub use analytics::services::fifo::{PortfolioTxRow, has_ambiguous_transactions};
pub use analytics::services::history::calculate_portfolio_history;
pub use analytics::services::nav_lookup::NavSnapshot;
pub use export::services::xlsx_writer::generate_portfolio_xlsx;
pub use ledger::backfill_missing_scheme_codes;
pub use ledger::repository::cas_ledger::DirectPortfolioLedgerProvider;
pub use ledger::repository::scheme_linker::DirectPortfolioMaintProvider;
pub use ledger::repository::stats::get_portfolio_account_stats;
pub use ledger::repository::transactions::{
    ManualTransactionInput, create_manual_transaction, delete_transaction,
    query_transactions, update_transaction,
};
pub use models::analytics::{GainTerm, PortfolioHistoryParams};
pub use routes::router;
pub use vault::provider::{SqlCipherVaultProvider, init_user_portfolio_db, user_portfolio_db_path};
