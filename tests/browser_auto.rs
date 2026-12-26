use mf_tracker::browser_auto::{
    config::BrowserAutoConfig,
    services::{
        cams_portal::{CamsPortalRequest, submit_cams_portal_form},
        driver::{BrowserMode, ManagedBrowserSession, resolve_cdp_ws_endpoint},
    },
};
use std::fs;

#[test]
fn test_browser_mode_parsing_and_three_tier_config() {
    assert_eq!(BrowserMode::parse("none").unwrap(), BrowserMode::None);
    assert_eq!(BrowserMode::parse("DISABLED").unwrap(), BrowserMode::None);
    assert_eq!(BrowserMode::parse("container").unwrap(), BrowserMode::Container);
    assert_eq!(BrowserMode::parse("Host").unwrap(), BrowserMode::Host);
    assert_eq!(BrowserMode::parse("bundled").unwrap(), BrowserMode::Bundled);
    assert!(BrowserMode::parse("firefox").is_err());

    let dir = std::env::temp_dir().join("mf_test_browser_cfg");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    unsafe { std::env::set_var("CONFIG_DIR", &dir); }

    fs::write(dir.join("browser_auto.json"), r#"{"enabled":false,"mode":"container","lookback_days":180,"window_width":1440}"#).unwrap();
    let cfg_disabled = BrowserAutoConfig::load();
    assert!(!cfg_disabled.is_enabled());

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
        std::env::remove_var("CONFIG_DIR");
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

    use chrono::{TimeZone, Utc};
    use chrono_tz::Asia::Kolkata;
    use mf_tracker::browser_auto::{repository::schedule_store::BrowserScheduleRecord, services::scheduler::is_schedule_due_at};
    let mut srec = BrowserScheduleRecord { user_id: "u1".into(), interval_days: 1, vault_password: "pw".into(), last_requested_at: None, last_status: None };
    let t_pm = Kolkata.with_ymd_and_hms(2026, 12, 26, 16, 10, 0).unwrap().with_timezone(&Utc);
    assert!(is_schedule_due_at(&srec, t_pm, 8, 0), "1st run must be immediate");
    srec.last_requested_at = Some("2026-12-26 10:40:00".into()); // 16:10 IST
    assert!(!is_schedule_due_at(&srec, Kolkata.with_ymd_and_hms(2026, 12, 27, 7, 59, 0).unwrap().with_timezone(&Utc), 8, 0));
    assert!(is_schedule_due_at(&srec, Kolkata.with_ymd_and_hms(2026, 12, 27, 8, 0, 0).unwrap().with_timezone(&Utc), 8, 0));
}
