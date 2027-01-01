 
crate::define_module_config! {
    module: "admin_ops",
    title: "Admin Console & Runtime Logging",
    description: "Hot-reload backend RUST_LOG verbosity, browser console logs, and SQL row cap.",
    struct AdminOpsConfig {
        max_sql_rows: usize = 500 => { kind: "int", categories: &["System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("ADMIN_MAX_SQL_ROWS"), label: "Max SQL Console Result Rows", description: "Maximum rows returned by SELECT queries in the Admin SQL Console.", min: 1.0, max: 10000.0, unit: "rows" },
        default_log_filter: String = "mf_tracker=trace,tower_http=debug".to_string() => { kind: "string", categories: &["System & Diagnostics"], group: "advanced", tier: "advanced", hot_reload: false, env: Some("RUST_LOG"), label: "Startup Default RUST_LOG Directive", description: "Initial tracing filter applied at process boot (use controls above for live reload).", example: "mf_tracker=info,tower_http=info" },
    }
}

 