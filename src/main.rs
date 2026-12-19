// Declare all folders and top-level modules in `src/`
mod api;
mod config;
mod models;
mod parsers;
mod repository;
mod services;
mod state;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::{routing::get, Router};
use rusqlite::Connection;
use tower_http::cors::{Any, CorsLayer};

use crate::api::dashboard_handler::get_dashboard;
use crate::repository::nav_repo;
use crate::services::nav_sync;
use crate::state::AppState;

// `#[tokio::main]` sets up the async runtime so our web server can handle
// multiple incoming browser requests concurrently.
#[tokio::main]
async fn main() {
    // 1. Read the folder path where SQLite databases will live.
    // In Docker, we'll set `DATA_DIR=/data`. If running locally without Docker,
    // it defaults to `./data` inside your project folder.
    let data_dir = env::var("DATA_DIR").unwrap_or_else(|_| "./data".to_string());
    let data_path = PathBuf::from(&data_dir);

    // Create the data folder automatically if it doesn't exist yet
    fs::create_dir_all(&data_path).expect("Failed to create DATA_DIR folder");

    // 2. Open (or create) the two SQLite databases inside that folder
    let portfolio_db_path = data_path.join("portfolio.db");
    let nav_db_path = data_path.join("amfi_nav.db");

    println!("Opening portfolio DB at: {:?}", portfolio_db_path);
    println!("Opening AMFI NAV DB at:  {:?}", nav_db_path);

    let portfolio_conn =
        Connection::open(&portfolio_db_path).expect("Failed to open portfolio.db");

    // Use `nav_repo::init_db` so WAL mode, busy_timeout, foreign keys, and `migrations/001_schema.sql` are applied
    let nav_conn =
        nav_repo::init_db(&nav_db_path).expect("Failed to initialize amfi_nav.db");

    // 3. Apply concurrency PRAGMAs and create the `transactions` table in `portfolio.db`
    portfolio_conn
        .execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS transactions (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                folio       TEXT NOT NULL,
                isin        TEXT NOT NULL,
                fund_name   TEXT NOT NULL,
                category    TEXT NOT NULL DEFAULT 'Equity',
                tx_date     TEXT NOT NULL,
                tx_type     TEXT NOT NULL,
                units       REAL NOT NULL,
                nav         REAL NOT NULL,
                amount      REAL NOT NULL
            );
            ",
        )
        .expect("Failed to initialize portfolio.db");

    // 4. Wrap both connections in `Arc<Mutex<...>>` so all web routes and background tasks share them safely
    let shared_state = AppState {
        portfolio_db: Arc::new(Mutex::new(portfolio_conn)),
        nav_db: Arc::new(Mutex::new(nav_conn)),
    };

    // 4b. Spawn the background AMFI sync worker (runs startup sync, historical backfill, and 11:15 PM IST nightly sync)
    tokio::spawn(nav_sync::start_background_sync_worker(
        shared_state.nav_db.clone(),
    ));

    // 5. Configure CORS so your separate frontend website can call this API
    // without the browser blocking it.
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    // 6. Build the URL router (map URL paths -> Rust handler functions)
    let app = Router::new()
        // Health check route to verify the container is alive
        .route("/api/health", get(|| async { "OK" }))
        // Dashboard data route
        .route("/api/dashboard", get(get_dashboard))
        // Attach our shared SQLite state and CORS rules
        .with_state(shared_state)
        .layer(cors);

    // 7. Start listening on 0.0.0.0:8080 (0.0.0.0 is required so Docker port mapping works)
    let port = env::var("PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("0.0.0.0:{}", port);
    println!("Server running on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Failed to bind to port");

    axum::serve(listener, app)
        .await
        .expect("Server crashed unexpectedly");
}
