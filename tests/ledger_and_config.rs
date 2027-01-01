use mf_tracker::{
    admin_ops::execute_sql_on_conn,
    config_loader::load_module_config,
    nav_sync::{init_db, upsert_nav_batch},
    portfolio::{
        ManualTransactionInput, backfill_missing_scheme_codes, config::PortfolioConfig,
        create_manual_transaction, delete_transaction, get_portfolio_account_stats,
        init_user_portfolio_db, query_transactions, update_transaction,
    },
    state::AppState,
};
use rusqlite::Connection;
use std::{fs, path::PathBuf};

#[test]
fn test_three_tier_config_loader_precedence_and_fallback() {
    let dir = std::env::temp_dir().join("mf_test_cfg_loader");
    let _ = fs::remove_dir_all(&dir);
    mf_tracker::config_loader::with_isolated_test_config_dir(&dir, true);

    fs::write(dir.join("portfolio.json"), r#"{"default_sec_112a_limit": 200000.0, "default_tx_days": 90}"#).unwrap();
    let from_json = PortfolioConfig::load();
    assert_eq!(from_json.default_sec_112a_limit, 200_000.0);
    assert_eq!(from_json.default_tx_days, 90);

    unsafe { std::env::set_var("PORTFOLIO_SEC_112A_LIMIT", "150000.0"); }
    let from_env = PortfolioConfig::load();
    assert_eq!(from_env.default_sec_112a_limit, 150_000.0);
    unsafe { std::env::remove_var("PORTFOLIO_SEC_112A_LIMIT"); }

    fs::write(dir.join("portfolio.json"), "{ broken json").unwrap();
    let fallback: PortfolioConfig = load_module_config("portfolio");
    assert_eq!(fallback.default_sec_112a_limit, 125_000.0);

    // Verify non-destructive reconciliation preserves user values & OVERWRITE_CONFIG=true resets them
    mf_tracker::state::reconcile_all_configs(&dir, false, false).unwrap();
    assert!(!dir.join(".bak").exists(), "keep_backups=false must not create .bak files");
    let raw_rich = fs::read_to_string(dir.join("portfolio.json")).unwrap();
    assert!(raw_rich.contains("\"default_sec_112a_limit\"") && raw_rich.contains("\"hot_reload\""));

    mf_tracker::state::reconcile_all_configs(&dir, true, false).unwrap();
    assert_eq!(PortfolioConfig::load().default_sec_112a_limit, 125_000.0);
    let _ = fs::remove_dir_all(&dir);

    // Keep repository sample.env synced with compiled src/<module>/config.rs schemas (no config/*.json in Git)
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let sample_env = mf_tracker::state::generate_sample_env();
    if fs::read_to_string(repo_root.join("sample.env")).ok().as_deref() != Some(sample_env.as_str()) {
        fs::write(repo_root.join("sample.env"), sample_env).unwrap();
    }
}
#[test]
fn test_manual_ledger_crud_filters_and_scheme_linker() {
    let dir = std::env::temp_dir().join("mf_test_ledger_linker");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let nav_p = dir.join("nav.db");
    let mut nav = init_db(&nav_p).unwrap();
    upsert_nav_batch(
        &mut nav,
        &[
            (1001, "INF879O01027".into(), String::new(), "Closed Old".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into()),
            (122639, "INF879O01027".into(), String::new(), "Active Flexi".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into()),
        ],
        &[(122639, "2026-12-20".into(), 96.44, None, None)],
    ).unwrap();
    nav.execute("UPDATE schemes SET status = 'closed' WHERE scheme_code = 1001", []).unwrap();

    let key = "1111111111111111111111111111111111111111111111111111111111111111";
    let mut port = init_user_portfolio_db(dir.join("p.db"), key).unwrap();

    let id1 = create_manual_transaction(&mut port, &ManualTransactionInput {
        folio_no: "F10".into(), amc_name: String::new(), isin: "inf879o01027".into(),
        fund_name: "Parag Parikh".into(), category: "Other".into(), tx_date: "2026-01-10".into(),
        tx_type: "Purchase".into(), description: "Buy".into(), units: 50.0, nav: 100.0,
        gross_amount: 5000.0, stamp_duty: 0.25, stt: 0.0,
    }).unwrap();
    let id2 = create_manual_transaction(&mut port, &ManualTransactionInput {
        folio_no: "F10".into(), amc_name: "PPFAS".into(), isin: "INF879O01027".into(),
        fund_name: "Parag Parikh".into(), category: "Equity".into(), tx_date: "2026-02-10".into(),
        tx_type: "Redemption".into(), description: "Sell".into(), units: 10.0, nav: 110.0,
        gross_amount: 1100.0, stamp_duty: 0.0, stt: 1.0,
    }).unwrap();

    let nav_prov = mf_tracker::nav_sync::SqliteNavProvider { nav_db_path: nav_p };
    assert_eq!(backfill_missing_scheme_codes(&mut port, &nav_prov).unwrap(), 2);
    let rows = query_transactions(&port, None, None, None, Some("INF879O01027"), Some("F10")).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].scheme_code, Some(122639));
    assert_eq!(rows[0].units, -10.0);
    assert_eq!(rows[0].net_amount, -1099.0);
    assert_eq!(rows[1].category, "Equity");

    update_transaction(&mut port, id1, &ManualTransactionInput {
        folio_no: "F10".into(), amc_name: "PPFAS".into(), isin: "INF879O01027".into(),
        fund_name: "Parag Parikh".into(), category: "Equity".into(), tx_date: "2026-01-12".into(),
        tx_type: "SIP".into(), description: "Updated".into(), units: 55.0, nav: 100.0,
        gross_amount: 5500.0, stamp_duty: 0.25, stt: 0.0,
    }).unwrap();
    assert_eq!(get_portfolio_account_stats(&port).unwrap().total_transactions, 2);

    let recent_rows = query_transactions(&port, Some(36500), None, None, Some("INF879O01027"), Some("F10")).unwrap();
    assert_eq!(recent_rows.len(), 2);
    assert!(query_transactions(&port, Some(30), None, None, Some("INF879O01027"), Some("F10")).unwrap().is_empty());

    delete_transaction(&mut port, id2).unwrap();
    assert!(delete_transaction(&mut port, 99999).is_err());
    assert_eq!(mf_tracker::utils::configured_tz(), chrono_tz::Asia::Kolkata);
    assert_eq!(mf_tracker::utils::utc_db_to_iso("2027-01-01 18:27:00"), "2027-01-01T18:27:00Z");
    assert_eq!(mf_tracker::utils::market_date_to_iso("2027-01-01"), "2027-01-01T23:59:00+05:30");

    assert_eq!(mf_tracker::utils::compute_amc_id("  HDFC   Mutual Fund "), mf_tracker::utils::compute_amc_id("hdfc mutual fund"));
    assert_ne!(mf_tracker::utils::compute_amc_id("HDFC Mutual Fund"), mf_tracker::utils::compute_amc_id("SBI Mutual Fund"));
    let _ = fs::remove_dir_all(&dir);
}
#[test]
fn test_admin_sql_truncation_and_log_filter_reloader() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE nums (n INTEGER); INSERT INTO nums VALUES (1),(2),(3);").unwrap();
    unsafe { std::env::set_var("ADMIN_MAX_SQL_ROWS", "2"); }
    let res = execute_sql_on_conn(&conn, "nav", "SELECT n FROM nums ORDER BY n").unwrap();
    unsafe { std::env::remove_var("ADMIN_MAX_SQL_ROWS"); }
    assert!(res.truncated);
    assert_eq!(res.rows.len(), 2);

    let st = AppState::new(
        PathBuf::from("/tmp/mf_log_t"), PathBuf::from("/tmp/mf_log_t/n.db"),
        Connection::open_in_memory().unwrap(), Connection::open_in_memory().unwrap(),
    ).with_log_reloader(std::sync::Arc::new(|dir| {
        if dir.contains("INVALID") { Err("bad directive".into()) } else { Ok(()) }
    }));
    assert!(st.set_log_filter("   ").is_err());
    assert!(st.set_log_filter("INVALID").is_err());
    assert_eq!(st.set_log_filter("mf_tracker=info").unwrap(), "mf_tracker=info");
}
