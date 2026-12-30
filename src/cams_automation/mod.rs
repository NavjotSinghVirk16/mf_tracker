mod api;
pub mod config;
mod repository;
mod services;

pub use api::routes::router;
pub use repository::store::{UpsertUserCamsSettings, get_user_view, record_sync_outcome, upsert_user_settings};
pub use services::imap_fetcher::extract_pdf_attachment;
pub use services::sync::{DirectCamsAutoProvider, next_poll_in_secs, run_imap_sync, start_background_poller};
