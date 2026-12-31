use super::{analytics::api::{capital_gains::*, dashboard::*, history::*}, export::api::export::*, ledger::api::{stats::*, transactions::*}};
use crate::state::AppState;
use axum::{Router, routing::{get, put}};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/dashboard", get(get_dashboard))
        .route("/api/capital-gains", get(get_capital_gains))
        .route("/api/transactions", get(get_transactions).post(create_transaction_handler))
        .route("/api/transactions/{id}", put(update_transaction_handler).delete(delete_transaction_handler))
        .route("/api/export/xlsx", get(export_portfolio_xlsx))
        .route("/api/portfolio-history", get(get_portfolio_history))
        .route("/api/portfolio/stats", get(get_portfolio_stats))
        .route("/api/portfolio/relink-schemes", axum::routing::post(relink_schemes_handler))
        .route("/api/portfolio/reviews/pending", get(get_pending_reviews_handler))
        .route("/api/portfolio/reviews/{id}/resolve", axum::routing::post(resolve_pending_review_handler))
        .route("/api/portfolio/reviews/{id}/snapshot", get(get_review_snapshot_handler))
}
