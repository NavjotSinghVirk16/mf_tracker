use axum::{body::Body, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use mf_tracker::{
    auth, build_api_router,
    browser_auto::{
        BrowserMode, CamsPortalRequest, ManagedBrowserSession, config::BrowserAutoConfig,
        resolve_cdp_ws_endpoint, submit_cams_portal_form,
    },
    nav_sync,
    portfolio::SqlCipherVaultProvider,
    state::AppState,
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tower::ServiceExt;

#[test]
fn test_browser_mode_parsing_and_three_tier_config() {
    assert_eq!(BrowserMode::parse("none").unwrap(), BrowserMode::None);
    assert_eq!(BrowserMode::parse("DISABLED").unwrap(), BrowserMode::None);
    assert_eq!(BrowserMode::parse("container").unwrap(), BrowserMode::Container);
    assert_eq!(BrowserMode::parse("Host").unwrap(), BrowserMode::Host);
    assert_eq!(BrowserMode::parse("bundled").unwrap(), BrowserMode::Bundled);
    assert!(BrowserMode::parse("firefox").is_err());

    let dir = std::env::temp_dir().join("mf_test_browser_cfg_unit");
    let _ = fs::remove_dir_all(&dir);
    mf_tracker::config_loader::with_isolated_test_config_dir(&dir, true);

    fs::write(dir.join("browser_auto.json"), r#"{"enabled":false,"mode":"container","lookback_days":180,"window_width":1440}"#).unwrap();
    let cfg_disabled = BrowserAutoConfig::load();
    assert!(!cfg_disabled.is_enabled());

    std::thread::sleep(std::time::Duration::from_millis(15));
    fs::write(dir.join("browser_auto.json"), r#"{"enabled":true,"mode":"container","lookback_days":180,"window_width":1440}"#).unwrap();
    let cfg_json = BrowserAutoConfig::load();
    assert_eq!(cfg_json.mode, "container");
    assert!(cfg_json.is_enabled());
    assert_eq!(cfg_json.lookback_days, 180);
    assert_eq!(cfg_json.window_width, 1440);

    unsafe {
        std::env::set_var("BROWSER_MODE", "bundled");
        std::env::set_var("BROWSER_CAS_LOOKBACK_DAYS", "90");
    }
    let cfg_env = BrowserAutoConfig::load();
    assert_eq!(cfg_env.mode, "bundled");
    assert_eq!(cfg_env.lookback_days, 90);
    unsafe {
        std::env::remove_var("BROWSER_MODE");
        std::env::remove_var("BROWSER_CAS_LOOKBACK_DAYS");
    }
    let _ = fs::remove_dir_all(&dir);
}
#[tokio::test]
async fn test_browser_driver_validation_and_cdp_endpoint_discovery() {
    let disabled_cfg = BrowserAutoConfig::default();
    assert!(!disabled_cfg.is_enabled());
    let err_none = ManagedBrowserSession::open(&disabled_cfg).await.err().unwrap();
    assert!(err_none.contains("disabled"));

    let missing_bin_cfg = BrowserAutoConfig {
        mode: "bundled".into(),
        chromium_bin: "/nonexistent/path/to/chromium_test_bin".into(),
        ..Default::default()
    };
    let err_bin = ManagedBrowserSession::open(&missing_bin_cfg).await.err().unwrap();
    assert!(err_bin.contains("not found"));

    let ws_direct = format!("{}{}{}/devtools/browser/abc", "ws:", "/", "/127.0.0.1:9222");
    assert_eq!(resolve_cdp_ws_endpoint(&ws_direct, 2).await.unwrap(), ws_direct);

    let bad_req = CamsPortalRequest {
        email: "user@example.com".into(),
        pan: "SHORT".into(),
        pdf_password: "secret".into(),
        from_date: None,
        to_date: None,
        dry_run: None,
    };
    let err_pan = submit_cams_portal_form(&missing_bin_cfg, &bad_req).await.err().unwrap();
    assert!(err_pan.contains("10-character PAN"));

    let mut date_req = bad_req.clone();
    date_req.pan = "ABCDE1234F".into();
    date_req.from_date = Some("1969-12-31".into());
    assert!(submit_cams_portal_form(&missing_bin_cfg, &date_req).await.err().unwrap().contains("1970-01-01"));
    date_req.from_date = Some("2025-05-01".into());
    date_req.to_date = Some("2025-04-01".into());
    assert!(submit_cams_portal_form(&missing_bin_cfg, &date_req).await.err().unwrap().contains("cannot be after To Date"));
    date_req.to_date = Some("2099-01-01".into());
    assert!(submit_cams_portal_form(&missing_bin_cfg, &date_req).await.err().unwrap().contains("cannot be after today"));

    use chrono::{TimeZone, Utc};
    use chrono_tz::Asia::Kolkata;
    use mf_tracker::browser_auto::{BrowserScheduleRecord, is_schedule_due_at};
    let mut srec = BrowserScheduleRecord { user_id: "u1".into(), enabled: true, interval_days: 1, last_requested_at: None, last_status: None, failed_attempts: 0, next_retry_at: None, next_scheduled_at: None };
    let t_pm = Kolkata.with_ymd_and_hms(2026, 12, 26, 16, 10, 0).unwrap().with_timezone(&Utc);
    assert!(is_schedule_due_at(&srec, t_pm, 8, 0), "1st run must be immediate");
    srec.last_requested_at = Some("2026-12-26 10:40:00".into()); // 16:10 IST
    assert!(!is_schedule_due_at(&srec, Kolkata.with_ymd_and_hms(2026, 12, 27, 7, 59, 0).unwrap().with_timezone(&Utc), 8, 0));
    assert!(is_schedule_due_at(&srec, Kolkata.with_ymd_and_hms(2026, 12, 27, 8, 0, 0).unwrap().with_timezone(&Utc), 8, 0));
}

#[tokio::test]
async fn test_http_browser_status_schedule_and_admin_feature_routes() {
    let dir = std::env::temp_dir().join("mf_test_browser_http");
    let cfg_dir = dir.join("config");
    let _ = fs::remove_dir_all(&dir);
    mf_tracker::config_loader::with_isolated_test_config_dir(&cfg_dir, true);
    unsafe {
        std::env::set_var("DATA_DIR", &dir);
        std::env::set_var("ADMIN_USER", "admin");
        std::env::set_var("ADMIN_PASSWORD", "SecretPass123!");
    }

    let nav_p = dir.join("amfi_nav.db");
    let nav = nav_sync::init_db(&nav_p).unwrap();
    let auth_db = auth::init_auth_db(dir.join("auth.db"), "admin", "SecretPass123!").unwrap();
    let app = build_api_router(
        AppState::new(dir.clone(), nav_p, nav, auth_db)
            .with_vault_provider(Arc::new(SqlCipherVaultProvider { data_dir: dir.clone() }))
            .with_cams_auto_provider(Arc::new(mf_tracker::cams_automation::DirectCamsAutoProvider)),
    );

    async fn call(app: &axum::Router, m: &str, u: &str, tok: Option<&str>, body: Option<Value>) -> (StatusCode, Value) {
        let mut b = Request::builder().method(m).uri(u);
        if let Some(t) = tok { b = b.header(header::AUTHORIZATION, format!("Bearer {t}")); }
        let req = match body { Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())).unwrap(), None => b.body(Body::empty()).unwrap() };
        let res = app.clone().oneshot(req).await.unwrap();
        let st = res.status();
        let v = serde_json::from_slice::<Value>(&res.into_body().collect().await.unwrap().to_bytes()).unwrap_or_default();
        (st, v)
    }

    let (_, reg) = call(&app, "POST", "/api/auth/register", None, Some(json!({"user_id":"navjot","password":"StrongPass123!"}))).await;
    let tok = reg["token"].as_str().unwrap();

    assert_eq!(call(&app, "GET", "/api/browser/status", Some(tok), None).await.1["mode"], "none");
    assert_eq!(call(&app, "POST", "/api/browser/schedule", Some(tok), Some(json!({"interval_days":7}))).await.1["interval_days"], 7);
    assert_eq!(call(&app, "GET", "/api/browser/schedule", Some(tok), None).await.1["interval_days"], 7);
    assert_eq!(call(&app, "POST", "/api/admin/configs/browser_auto", Some(tok), Some(json!({"values":{"enabled":false}}))).await.0, StatusCode::OK);
    assert_eq!(call(&app, "POST", "/api/browser/cams-cas-request", Some(tok), Some(json!({"email":"u@t.com","pan":"ABCDE1234F","pdf_password":"pw"}))).await.0, StatusCode::BAD_REQUEST);

    unsafe { std::env::remove_var("DATA_DIR"); }
    let _ = fs::remove_dir_all(&dir);
}
