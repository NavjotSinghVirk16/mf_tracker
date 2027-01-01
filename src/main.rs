use axum::{
    extract::Request,
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use std::sync::Arc;
use tower_http::{
    cors::{Any, CorsLayer},
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing::{debug, info, trace};
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, reload, util::SubscriberInitExt};

use mf_tracker::{
    auth, build_api_router, cams_automation,
    config::AppConfig,
    nav_sync,
    state::{AppState, LogReloadFn},
};

#[tokio::main]
async fn main() {
    let default_log = mf_tracker::admin_ops::config::AdminOpsConfig::load().default_log_filter;
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(&default_log));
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

    let log_reloader: LogReloadFn = Arc::new(move |directive: &str| {
        let parsed = EnvFilter::try_new(directive)
            .map_err(|e| format!("Invalid RUST_LOG directive '{}': {}", directive, e))?;
        reload_handle
            .reload(parsed)
            .map_err(|e| format!("Failed reloading tracing filter: {}", e))
    });

    // 1. Load DATA_DIR, PORT, ADMIN_USER, and ADMIN_PASSWORD from environment
    let cfg = AppConfig::from_env();
    let overwrite_cfg = std::env::var("OVERWRITE_CONFIG")
        .map(|v| v.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let _ = mf_tracker::state::reconcile_all_configs(
        &mf_tracker::state::resolve_config_dir(),
        overwrite_cfg,
        true,
    );
    mf_tracker::state::sync_static_dir_on_boot(&cfg.static_dir);

    info!(
        data_dir = ?cfg.data_dir,
        static_dir = ?cfg.static_dir,
        nav_db = ?cfg.nav_db_path,
        auth_db = ?cfg.auth_db_path,
        port = cfg.port,
        "Booting MF Tracker server configuration"
    );

    // 2. Open (or create) shared `amfi_nav.db` with `migrations/001_schema.sql`
    let nav_conn = nav_sync::init_db(&cfg.nav_db_path).expect("Failed to initialize amfi_nav.db");

    // 3. Unlock (or initialize) SQLCipher-encrypted `auth.db` using admin credentials
    let auth_conn = auth::init_auth_db(&cfg.auth_db_path, &cfg.admin_user, &cfg.admin_password)
        .expect("Failed to unlock/initialize encrypted auth.db");

    // 4. Build shared `AppState` (includes `SyncCoordinator` with `Semaphore(1)`)
    let vault = Arc::new(mf_tracker::portfolio::SqlCipherVaultProvider {
        data_dir: cfg.data_dir.clone(),
    });
    let nav_prov = Arc::new(nav_sync::SqliteNavProvider {
        nav_db_path: cfg.nav_db_path.clone(),
    });
    let mut shared_state = AppState::new(
        cfg.data_dir.clone(),
        cfg.nav_db_path.clone(),
        nav_conn,
        auth_conn,
    )
    .with_vault_provider(vault)
    .with_nav_provider(nav_prov)
    .with_log_reloader(log_reloader);
    let id_prov = Arc::new(auth::SqliteIdentityProvider {
        auth_db: shared_state.auth_db.clone(),
    });
    shared_state = shared_state
        .with_identity_provider(id_prov)
        .with_cas_ingest_provider(Arc::new(mf_tracker::cas_ingest::DirectCasIngestProvider))
        .with_portfolio_ledger_provider(Arc::new(
            mf_tracker::portfolio::DirectPortfolioLedgerProvider,
        ))
        .with_portfolio_maint_provider(Arc::new(
            mf_tracker::portfolio::DirectPortfolioMaintProvider,
        ))
        .with_cams_auto_provider(Arc::new(cams_automation::DirectCamsAutoProvider))
        .with_ai_provider(Arc::new(
            mf_tracker::ai_assistant::DirectAiAssistantProvider,
        ));
    let relink_state = shared_state.clone();
    shared_state.sync_coordinator.set_post_sync_hook(Arc::new(move || {
        let _ = relink_state.relink_all_unlocked_sessions();
    }));

    // 5. Spawn background workers (AMFI NAV sync, CAMS IMAP poller, browser CAS scheduler)
    tokio::spawn(nav_sync::start_background_sync_worker(
        shared_state.sync_coordinator.clone(),
        shared_state.startup_ready.clone(),
    ));

    tokio::spawn(cams_automation::start_background_poller(
        shared_state.clone(),
    ));
    tokio::spawn(
        mf_tracker::browser_auto::start_background_browser_scheduler(shared_state.clone()),
    );

    // 6. Configure CORS (same-origin by default; optional CORS_ORIGIN override)
    let cors = match std::env::var("CORS_ORIGIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(origin) if origin == "*" => CorsLayer::new().allow_origin(Any).allow_methods(Any).allow_headers(Any),
        Some(origin) => {
            let origins: Vec<HeaderValue> = origin
                .split(',')
                .filter_map(|o| HeaderValue::from_str(o.trim()).ok())
                .collect();
            CorsLayer::new().allow_origin(origins).allow_methods(Any).allow_headers(Any)
        }
        None => CorsLayer::new().allow_methods(Any).allow_headers(Any),
    };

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
    let shutdown_state = shared_state.clone();
    let app = build_api_router(shared_state)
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
        .fallback_service(static_service)
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(no_cache_static))
        .layer(cors);

    let addr = format!("0.0.0.0:{}", cfg.port);
    info!(%addr, "HTTP server listening and ready");

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Failed to bind to port");

    let sig_tx = shutdown_state.shutdown_tx.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        let _ = sig_tx.send(true);
    })
    .await
    .expect("Server crashed unexpectedly");

    info!("Shutdown signal received; locking user vaults and checkpointing SQLite WALs");
    if let Ok(mut map) = shutdown_state.sessions.write() {
        map.clear();
    }
    if let Ok(nav) = shutdown_state.nav_db.lock() {
        let _ = nav.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    if let Ok(auth) = shutdown_state.auth_db.lock() {
        let _ = auth.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    info!("Graceful shutdown complete");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
