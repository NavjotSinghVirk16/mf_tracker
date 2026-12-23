mod api;
mod config;
mod models;
mod parsers;
mod repository;
mod services;
mod state;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use rust_embed::RustEmbed;
use tower_http::cors::{Any, CorsLayer};

#[derive(RustEmbed)]
#[folder = "static/"]
struct StaticAssets;

use crate::api::{
    auth_handler::{
        admin_delete_user, admin_list_users, admin_reset_user_password, admin_update_user_role,
        change_password, get_profile, login, logout, me, register, update_profile,
    },
    cas_handler::upload_cas_pdf,
    dashboard_handler::{
        export_portfolio_xlsx, get_capital_gains, get_dashboard, get_portfolio_history,
        get_transactions,
    },
    sync_handler::{get_sync_health, run_admin_sql, run_maintenance_action, trigger_backfill},
};

use crate::config::AppConfig;
use crate::repository::{auth_repo, nav_repo};
use crate::services::nav_sync;
use crate::state::AppState;

#[tokio::main]
async fn main() {
    // 1. Load DATA_DIR, PORT, ADMIN_USER, and ADMIN_PASSWORD from environment
    let cfg = AppConfig::from_env();

    println!("Using DATA_DIR:         {:?}", cfg.data_dir);
    println!("Opening AMFI NAV DB at: {:?}", cfg.nav_db_path);
    println!("Opening Auth DB at:     {:?}", cfg.auth_db_path);

    // 2. Open (or create) shared `amfi_nav.db` with `migrations/001_schema.sql`
    let nav_conn = nav_repo::init_db(&cfg.nav_db_path).expect("Failed to initialize amfi_nav.db");

    // 3. Unlock (or initialize) SQLCipher-encrypted `auth.db` using admin credentials
    let auth_conn =
        auth_repo::init_auth_db(&cfg.auth_db_path, &cfg.admin_user, &cfg.admin_password)
            .expect("Failed to unlock/initialize encrypted auth.db");

    // 4. Build shared `AppState` (includes `SyncCoordinator` with `Semaphore(1)`)
    let shared_state = AppState::new(cfg.data_dir.clone(), nav_conn, auth_conn);

    // 5. Spawn background AMFI sync worker (startup sweep + 10:30 AM IST & 11:45 PM IST schedules)
    tokio::spawn(nav_sync::start_background_sync_worker(
        shared_state.sync_coordinator.clone(),
    ));

    // 6. Configure CORS
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    async fn serve_index() -> Response {
        match StaticAssets::get("index.html") {
            Some(file) => Html(file.data).into_response(),
            None => (StatusCode::NOT_FOUND, "index.html missing").into_response(),
        }
    }

    async fn serve_static(uri: Uri) -> Response {
        let path = uri.path().trim_start_matches('/');
        if !path.is_empty() {
            if let Some(file) = StaticAssets::get(path) {
                let mime = mime_guess::from_path(path).first_or_octet_stream();
                return ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response();
            }
        }
        serve_index().await
    }

    // 7. Build Axum router
    let app = Router::new()
        .route("/", get(serve_index))
        .route("/api/health", get(|| async { "OK" }))
        // AMFI NAV sync health diagnostics & manual/date-specific backfill endpoints
        .route("/api/health/sync", get(get_sync_health))
        .route("/api/sync/backfill", post(trigger_backfill))
        // Authentication & session endpoints
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        // Protected portfolio, CAMS CAS import & tax reporting endpoints
        .route("/api/dashboard", get(get_dashboard))
        .route("/api/capital-gains", get(get_capital_gains))
        .route("/api/transactions", get(get_transactions))
        .route("/api/export/xlsx", get(export_portfolio_xlsx))
        .route("/api/portfolio-history", get(get_portfolio_history))
        .route("/api/auth/profile", get(get_profile).post(update_profile))
        .route("/api/auth/change-password", post(change_password))
        // Admin-only user management & DB maintenance endpoints
        .route("/api/admin/users", get(admin_list_users))
        .route("/api/admin/users/{user_id}", delete(admin_delete_user))
        .route("/api/admin/users/{user_id}/role", post(admin_update_user_role))
        .route(
            "/api/admin/users/{user_id}/reset-password",
            post(admin_reset_user_password),
        )
        .route("/api/admin/maintenance/action", post(run_maintenance_action))
        .route("/api/admin/maintenance/sql", post(run_admin_sql))
        .route(
            "/api/cas/upload",
            post(upload_cas_pdf).layer(DefaultBodyLimit::max(25 * 1024 * 1024)), // 25 MB max CAS PDF
        )
        .with_state(shared_state)
        .fallback(get(serve_static))
        .layer(cors);

    let addr = format!("0.0.0.0:{}", cfg.port);
    println!("Server running on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Failed to bind to port");

    axum::serve(listener, app)
        .await
        .expect("Server crashed unexpectedly");
}
