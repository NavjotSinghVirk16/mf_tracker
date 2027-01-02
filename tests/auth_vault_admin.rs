use axum::{body::Body, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use mf_tracker::{
    admin_ops::execute_sql_on_conn,
    auth::{
        admin_reset_user_password_and_rekey, change_user_password_and_rekey, init_auth_db,
        register_user_with_details, set_user_role, verify_login_and_derive_key,
    },
    build_api_router, nav_sync,
    portfolio::{SqlCipherVaultProvider, init_user_portfolio_db, user_portfolio_db_path},
    state::AppState,
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tower::ServiceExt;

#[test]
fn test_sqlcipher_vault_rekey_preserves_data_across_user_and_admin_resets() {
    let dir = std::env::temp_dir().join("mf_test_vault_rekey");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let mut auth = init_auth_db(dir.join("auth.db"), "root", "AdminRootPass1!").unwrap();
    let (r1, k1) = register_user_with_details(&auth, "alice", "Alice", "a@b.com", "InitialPass123!").unwrap();
    assert_eq!(r1, "admin");
    let (r2, _) = register_user_with_details(&auth, "bob", "Bob", "b@b.com", "ViewerKey88!").unwrap();
    assert_eq!(r2, "user");

    assert!(register_user_with_details(&auth, "navjot", "Navjot Singh", "n@t.com", "weakpass").is_err(), "Missing uppercase/digit/symbol must be blocked");
    assert!(register_user_with_details(&auth, "navjot", "Navjot Singh", "n@t.com", "N@vSecret99!").is_ok(), "All 4 character classes & >=8 chars must succeed");

    let db_path = user_portfolio_db_path(&dir, "alice");
    let port = init_user_portfolio_db(&db_path, &k1).unwrap();
    port.execute("INSERT INTO folios (folio_no, amc_name) VALUES ('998877', 'PPFAS')", []).unwrap();

    change_user_password_and_rekey(&mut auth, &port, "alice", "InitialPass123!", "ChangedPass456!").unwrap();
    drop(port);

    let (_, _, k2) = verify_login_and_derive_key(&auth, "alice", "ChangedPass456!").unwrap();
    let port_reopened = init_user_portfolio_db(&db_path, &k2).unwrap();
    let folio: String = port_reopened.query_row("SELECT folio_no FROM folios", [], |r| r.get(0)).unwrap();
    assert_eq!(folio, "998877");
    drop(port_reopened);

    let ro_port = rusqlite::Connection::open(&db_path).unwrap();
    assert!(change_user_password_and_rekey(&mut auth, &ro_port, "alice", "ChangedPass456!", "ShouldRollback999!").is_err());
    assert!(verify_login_and_derive_key(&auth, "alice", "ChangedPass456!").is_ok(), "Failed rekey must roll back auth.db");
    drop(ro_port);

    assert!(admin_reset_user_password_and_rekey(&mut auth, &db_path, "alice", "AdminOverride789!").unwrap());
    let (_, _, k3) = verify_login_and_derive_key(&auth, "alice", "AdminOverride789!").unwrap();
    let port_final = init_user_portfolio_db(&db_path, &k3).unwrap();
    let folio2: String = port_final.query_row("SELECT folio_no FROM folios", [], |r| r.get(0)).unwrap();
    assert_eq!(folio2, "998877");

    assert!(set_user_role(&auth, "alice", "user").is_err(), "Last admin cannot be demoted");
    let sql_res = execute_sql_on_conn(&port_final, "portfolio", "SELECT folio_no FROM folios").unwrap();
    assert_eq!(sql_res.rows_affected, 1);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_admin_http_users_sql_log_level_and_feature_routes() {
    let dir = std::env::temp_dir().join("mf_test_admin_http");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    mf_tracker::config_loader::with_isolated_test_config_dir(&dir, true);

    let nav_p = dir.join("amfi_nav.db");
    let nav = nav_sync::init_db(&nav_p).unwrap();
    let auth_db = init_auth_db(dir.join("auth.db"), "root", "AdminRootPass1!").unwrap();
    let st = AppState::new(dir.clone(), nav_p.clone(), nav, auth_db)
        .with_vault_provider(Arc::new(SqlCipherVaultProvider { data_dir: dir.clone() }))
        .with_nav_provider(Arc::new(nav_sync::SqliteNavProvider { nav_db_path: nav_p }))
        .with_portfolio_maint_provider(Arc::new(mf_tracker::portfolio::DirectPortfolioMaintProvider))
        .with_log_reloader(Arc::new(|_| Ok(())));
    let app = build_api_router(st);

    async fn call(app: &axum::Router, m: &str, u: &str, tok: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut b = Request::builder().method(m).uri(u);
        if let Some(t) = tok { b = b.header(header::AUTHORIZATION, format!("Bearer {t}")); }
        let req = match body {
            Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let res = app.clone().oneshot(req).await.unwrap();
        let s = res.status();
        let v = serde_json::from_slice::<Value>(&res.into_body().collect().await.unwrap().to_bytes()).unwrap_or_default();
        (s, v)
    }

    let (_, admin) = call(&app, "POST", "/api/auth/register", None, Some(json!({"user_id":"alice","password":"VaultOwner99!"}))).await;
    let a_tok = admin["token"].as_str().unwrap();
    let (_, bob) = call(&app, "POST", "/api/auth/register", None, Some(json!({"user_id":"bob","password":"ViewerKey88!"}))).await;
    let b_tok = bob["token"].as_str().unwrap();

    assert_eq!(call(&app, "GET", "/api/about", None, None).await.0, StatusCode::UNAUTHORIZED);
    let (about_st, about_v) = call(&app, "GET", "/api/about", Some(b_tok), None).await;
    assert_eq!(about_st, StatusCode::OK);
    assert_eq!(about_v["version"], env!("CARGO_PKG_VERSION"));
    assert!(!about_v["disclaimers"].as_array().unwrap().is_empty());

    assert_eq!(call(&app, "GET", "/api/admin/users", Some(b_tok), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&app, "GET", "/api/admin/users", Some(a_tok), None).await.1.as_array().unwrap().len(), 2);
    assert_eq!(call(&app, "POST", "/api/admin/users/bob/role", Some(a_tok), Some(json!({"role":"admin"}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "POST", "/api/admin/users/bob/reset-password", Some(a_tok), Some(json!({"new_password":"RotatedKey77!"}))).await.0, StatusCode::OK);
    let (_, bob_login) = call(&app, "POST", "/api/auth/login", None, Some(json!({"user_id":"bob","password":"RotatedKey77!"}))).await;
    assert_eq!(bob_login["must_change_password"], true);
    let b_tok2 = bob_login["token"].as_str().unwrap();
    assert_eq!(call(&app, "GET", "/api/dashboard", Some(b_tok2), None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(call(&app, "POST", "/api/auth/change-password", Some(b_tok2), Some(json!({"current_password":"RotatedKey77!","new_password":"ViewerKey88!"}))).await.0, StatusCode::BAD_REQUEST, "Password reuse must be blocked");
    assert_eq!(call(&app, "POST", "/api/auth/change-password", Some(b_tok2), Some(json!({"current_password":"RotatedKey77!","new_password":"FreshVault66!"}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "GET", "/api/auth/me", Some(b_tok2), None).await.0, StatusCode::UNAUTHORIZED, "All sessions must be revoked after password change");

    assert_eq!(call(&app, "POST", "/api/admin/maintenance/sql", Some(a_tok), Some(json!({"target_db":"auth","sql":"SELECT COUNT(*) FROM users"}))).await.1["rows"][0][0], 2);
    let (_, red_sql) = call(&app, "POST", "/api/admin/maintenance/sql", Some(a_tok), Some(json!({"target_db":"auth","sql":"SELECT user_id, portfolio_key_hex, password_hash FROM users LIMIT 1"}))).await;
    assert_eq!(red_sql["rows"][0][1], "[REDACTED]");
    assert_eq!(red_sql["rows"][0][2], "[REDACTED]");
    assert_eq!(call(&app, "POST", "/api/admin/maintenance/action", Some(a_tok), Some(json!({"action":"wal_checkpoint"}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "POST", "/api/admin/log-level", Some(a_tok), Some(json!({"filter":"mf_tracker=info"}))).await.1["filter"], "mf_tracker=info");
    assert_eq!(call(&app, "GET", "/api/admin/configs", Some(a_tok), None).await.1.as_array().unwrap().len(), 8);
    let (p_st, p_v) = call(&app, "POST", "/api/auth/profile", Some(a_tok), Some(json!({"display_name":"Alice","email":"a@t.com","short_horizon_return_mode":"simple_under_30d","zoom_return_mode":"apply_window_threshold","gemini_api_key":"AIzaTestKey123","ai_features":{"isin_disambiguation":true,"tx_reversal_review":true,"tax_harvest_insights":false}}))).await;
    assert_eq!(p_st, StatusCode::OK);
    assert_eq!(p_v["short_horizon_return_mode"], "simple_under_30d");
    assert_eq!(p_v["zoom_return_mode"], "apply_window_threshold");
    assert_eq!(p_v["has_gemini_api_key"], true);
    assert!(p_v.get("gemini_api_key").is_none(), "Raw Gemini key must never be serialized to client");
    assert_eq!(p_v["ai_features"]["tx_reversal_review"], true);
    let (_, p_clr) = call(&app, "POST", "/api/auth/profile", Some(a_tok), Some(json!({"display_name":"Alice","email":"a@t.com","clear_gemini_api_key":true}))).await;
    assert_eq!(p_clr["has_gemini_api_key"], false);
    assert_eq!(call(&app, "POST", "/api/admin/configs/portfolio", Some(a_tok), Some(json!({"values":{"default_sec_112a_limit":150000.0}}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "POST", "/api/admin/configs/auth", Some(a_tok), Some(json!({"values":{"allow_registration":false}}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "DELETE", "/api/admin/users/bob", Some(a_tok), None).await.0, StatusCode::OK);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_app_state_sessions_and_startup_ready_flag() {
    let empty_nav = nav_sync::init_db(":memory:").unwrap();
    let st = AppState::new("/tmp/mf_st_1".into(), "/tmp/mf_st_1/n.db".into(), empty_nav, rusqlite::Connection::open_in_memory().unwrap());
    assert!(!st.is_startup_ready());
    assert!(Arc::ptr_eq(&st.nav_db, &st.sync_coordinator.nav_db));
    let tok = st.create_session("navjot".into(), rusqlite::Connection::open_in_memory().unwrap());
    assert_eq!(tok.len(), 64);
    assert_eq!(st.get_session(&tok).unwrap().0, "navjot");
    st.remove_session(&tok);
    assert!(st.get_session(&tok).is_none());

    let mut seeded = nav_sync::init_db(":memory:").unwrap();
    nav_sync::upsert_nav_batch(&mut seeded, &[(122639, "INF879O01027".into(), String::new(), "PPFAS".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into())], &[(122639, "2026-12-20".into(), 96.44, None, None)]).unwrap();
    let st2 = AppState::new("/tmp/mf_st_2".into(), "/tmp/mf_st_2/n.db".into(), seeded, rusqlite::Connection::open_in_memory().unwrap())
        .with_portfolio_maint_provider(Arc::new(mf_tracker::portfolio::DirectPortfolioMaintProvider));
    assert!(st2.is_startup_ready());
    let _t1 = st2.create_session("navjot".into(), rusqlite::Connection::open_in_memory().unwrap());
    let _t2 = st2.create_session("navjot".into(), rusqlite::Connection::open_in_memory().unwrap());
    let _t3 = st2.create_session("alice".into(), rusqlite::Connection::open_in_memory().unwrap());
    assert_eq!(st2.unlocked_session_vaults().len(), 2);
}
