mod api;
mod config;
mod models;
mod parsers;
mod repository;
mod services;
mod state;

use axum::{
    Router,
    extract::{DefaultBodyLimit, Request},
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
    routing::{delete, get, post},
};
use tower_http::{
    cors::{Any, CorsLayer},
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use std::sync::Arc;
use tracing::{debug, info, trace};
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, reload, util::SubscriberInitExt};

use crate::api::{
    auth_handler::{
        add_portfolio_share, admin_delete_user, admin_list_users, admin_reset_user_password,
        admin_update_user_role, approve_share_request_handler, change_password,
        create_share_request_handler, decline_share_request_handler, get_portfolio_shares,
        get_profile, login, logout, me, register, remove_portfolio_share, search_share_users,
        update_profile,
    },
    cas_handler::upload_cas_pdf,
    dashboard_handler::{
        create_transaction_handler, delete_transaction_handler, export_portfolio_xlsx,
        get_capital_gains, get_dashboard, get_portfolio_history, get_transactions,
        update_transaction_handler,
    },
    sync_handler::{
        get_log_level, get_sync_health, run_admin_sql, run_maintenance_action, set_log_level,
        stream_nav_events, trigger_backfill,
    },
};

use crate::config::AppConfig;
use crate::repository::{auth_repo, nav_repo};
use crate::services::nav_sync;
use crate::state::AppState;

#[tokio::main]
async fn main() {
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("mf_tracker=trace,tower_http=debug"));
    let (filter_layer, reload_handle) = reload::Layer::new(env_filter);
    tracing_subscriber::registry()
        .with(filter_layer)
        .with(
            fmt::layer()
                .with_target(true)
                .with_level(true)
                .with_ansi(false),
        )
        .init();

    let log_reloader: crate::state::LogReloadFn = Arc::new(move |directive: &str| {
        let parsed = EnvFilter::try_new(directive)
            .map_err(|e| format!("Invalid RUST_LOG directive '{}': {}", directive, e))?;
        reload_handle
            .reload(parsed)
            .map_err(|e| format!("Failed reloading tracing filter: {}", e))
    });

    // 1. Load DATA_DIR, PORT, ADMIN_USER, and ADMIN_PASSWORD from environment
    let cfg = AppConfig::from_env();

    info!(
        data_dir = ?cfg.data_dir,
        static_dir = ?cfg.static_dir,
        nav_db = ?cfg.nav_db_path,
        auth_db = ?cfg.auth_db_path,
        port = cfg.port,
        "Booting MF Tracker server configuration"
    );

    // 2. Open (or create) shared `amfi_nav.db` with `migrations/001_schema.sql`
    let nav_conn = nav_repo::init_db(&cfg.nav_db_path).expect("Failed to initialize amfi_nav.db");

    // 3. Unlock (or initialize) SQLCipher-encrypted `auth.db` using admin credentials
    let auth_conn =
        auth_repo::init_auth_db(&cfg.auth_db_path, &cfg.admin_user, &cfg.admin_password)
            .expect("Failed to unlock/initialize encrypted auth.db");

    // 4. Build shared `AppState` (includes `SyncCoordinator` with `Semaphore(1)`)
    let shared_state = AppState::new(cfg.data_dir.clone(), cfg.nav_db_path.clone(), nav_conn, auth_conn)
        .with_log_reloader(log_reloader);

    // 5. Spawn background AMFI sync worker (startup sweep + 10:30 AM IST & 11:45 PM IST schedules)
    tokio::spawn(nav_sync::start_background_sync_worker(
        shared_state.sync_coordinator.clone(),
    ));

    // 6. Configure CORS
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let spa_fallback = ServeFile::new(cfg.static_dir.join("index.html"));
    let static_service = ServeDir::new(&cfg.static_dir).not_found_service(spa_fallback);

    async fn no_cache_static(req: Request, next: Next) -> Response {
        let method = req.method().clone();
        let path = req.uri().path().to_owned();
        trace!(%method, %path, "Incoming HTTP request");
        let mut res = next.run(req).await;
        if path.ends_with(".js") || path.ends_with(".html") || path == "/" {
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache, must-revalidate"),
            );
        }
        debug!(%method, %path, status = %res.status(), "Completed HTTP request");
        res
    }

    // 7. Build Axum router
    let health_state = shared_state.clone();
    let app = Router::new()
        .route(
            "/api/health",
            get(move || {
                let st = health_state.clone();
                async move {
                    if st.is_startup_ready() {
                        (axum::http::StatusCode::OK, axum::Json(serde_json::json!({ "ready": true, "status": "OK" })))
                    } else {
                        (axum::http::StatusCode::SERVICE_UNAVAILABLE, axum::Json(serde_json::json!({ "ready": false, "status": "Initializing AMFI NAV database..." })))
                    }
                }
            }),
        )
        // AMFI NAV sync health diagnostics, SSE live events & manual backfill endpoints
        .route("/api/events", get(stream_nav_events))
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
        .route("/api/transactions", get(get_transactions).post(create_transaction_handler))
        .route("/api/transactions/{id}", axum::routing::put(update_transaction_handler).delete(delete_transaction_handler))
        .route("/api/export/xlsx", get(export_portfolio_xlsx))
        .route("/api/portfolio-history", get(get_portfolio_history))
        .route("/api/auth/profile", get(get_profile).post(update_profile))
        .route("/api/auth/change-password", post(change_password))
        .route("/api/auth/shares", get(get_portfolio_shares).post(add_portfolio_share))
        .route("/api/auth/shares/{viewer_id}", delete(remove_portfolio_share))
        .route("/api/auth/users/search", get(search_share_users))
        .route("/api/auth/share-requests", post(create_share_request_handler))
        .route("/api/auth/share-requests/{requester_id}/approve", post(approve_share_request_handler))
        .route("/api/auth/share-requests/{user_id}", delete(decline_share_request_handler))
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
        .route("/api/admin/log-level", get(get_log_level).post(set_log_level))
        .route(
            "/api/cas/upload",
            post(upload_cas_pdf).layer(DefaultBodyLimit::max(25 * 1024 * 1024)), // 25 MB max CAS PDF
        )
        .with_state(shared_state)
        .fallback_service(static_service)
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(no_cache_static))
        .layer(cors);

    let addr = format!("0.0.0.0:{}", cfg.port);
    info!(%addr, "HTTP server listening and ready");

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Failed to bind to port");

    axum::serve(listener, app)
        .await
        .expect("Server crashed unexpectedly");
}
