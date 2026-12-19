// `State` lets Axum hand us our `AppState` (database connections).
// `Json` automatically converts our return struct into an HTTP JSON response.
use axum::{extract::State, http::StatusCode, Json};

use crate::models::analytics::DashboardResponse;
use crate::services::report_service;
use crate::state::AppState;

// `pub async fn` means this function can pause while waiting for I/O without freezing the server.
// It returns a `Result`: either `Ok(Json(...))` or an HTTP error status code.
pub async fn get_dashboard(
    State(state): State<AppState>,
) -> Result<Json<DashboardResponse>, StatusCode> {
    // SQLite (`rusqlite`) reads files on disk, which can block the CPU briefly.
    // `spawn_blocking` moves that database work onto a dedicated background thread
    // so the web server stays snappy for other requests.
    let dashboard_data = tokio::task::spawn_blocking(move || {
        // Lock the portfolio database safely
        let _portfolio_conn = state.portfolio_db.lock().unwrap();
        let _nav_conn = state.nav_db.lock().unwrap();

        // Step A: Call `repository` functions to load transactions & NAVs from SQLite
        let transactions = Vec::new(); // placeholder for repository::get_all_transactions(&portfolio_conn)
        let latest_navs = std::collections::HashMap::new();
        let yesterday_navs = std::collections::HashMap::new();

        // Step B: Pass the loaded data to our pure math service
        report_service::calculate_dashboard(&transactions, &latest_navs, &yesterday_navs)
    })
    .await
    // `.map_err(...)` converts any background thread panic into an HTTP 500 error
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Wrap the result in `Json(...)` and return `Ok` (HTTP 200 OK)
    Ok(Json(dashboard_data))
}
