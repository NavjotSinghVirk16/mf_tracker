use axum::{body::Body, http::{Request, StatusCode, header}};
use chrono::{NaiveDate, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use http_body_util::BodyExt;
use mf_tracker::{
    auth, build_api_router,
    cams_automation::{
        UpsertUserCamsSettings, config::CamsAutoConfig, get_user_view, next_poll_in_secs,
        record_sync_outcome, upsert_user_settings,
    },
    nav_sync::{
        build_amfi_history_url, init_db, next_ist_schedule, parse_amfi_text_with_ceiling,
        upsert_nav_batch, validate_amfi_payload,
    },
    portfolio::SqlCipherVaultProvider,
    state::AppState,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

#[test]
fn test_amfi_payload_validation_and_semicolon_parser() {
    assert!(!validate_amfi_payload("   \n  ").unwrap());
    assert!(!validate_amfi_payload("No data found on the basis of selected parameters").unwrap());
    assert!(!validate_amfi_payload("Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date\n").unwrap());
    assert!(validate_amfi_payload("<!DOCTYPE html><html><body>Maintenance</body></html>").is_err());
    assert!(validate_amfi_payload("122639;INF879O01027;-;Parag Parikh;Direct;Growth;96.44;20-Dec-2026\n122639;truncated").is_err());

    let raw = "\
Open Ended Schemes ( Equity Scheme - Flexi Cap Fund )\n\
PPFAS Mutual Fund\n\
Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date\n\
122639;INF879O01027;-;Parag Parikh Flexi Cap Fund;Direct Plan;Growth Option;96.44;20-Dec-2026\n\
122639;INF879O01027;-;Parag Parikh Flexi Cap Fund;Direct Plan;Growth Option;99.99;31-Dec-2026\n\
122640;INF879O01019;NA;Parag Parikh Flexi Cap Fund;Regular Plan;Growth Option;N.A.;20-Dec-2026\n";

    let ceiling = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let (schemes, navs) = parse_amfi_text_with_ceiling(raw, ceiling).unwrap();
    assert_eq!(schemes.len(), 1);
    assert_eq!(navs.len(), 1);
    assert_eq!(schemes[0].0, 122639);
    assert_eq!(schemes[0].6, "PPFAS Mutual Fund");
    assert_eq!(schemes[0].7, "Equity");
    assert_eq!(navs[0].1, "2026-12-20");

    let url = build_amfi_history_url(1, "01-Dec-2026", "20-Dec-2026");
    assert!(url.contains("tp=1&frmdt=01-Dec-2026&todt=20-Dec-2026"));
}
#[test]
fn test_ist_scheduler_morning_night_and_rollover_windows() {
    let before_morning_ist = Kolkata.with_ymd_and_hms(2026, 12, 26, 9, 15, 0).unwrap().with_timezone(&Utc);
    let (_, lbl1, wait1) = next_ist_schedule(before_morning_ist);
    assert_eq!(lbl1, "scheduled_morning_ist");
    assert_eq!(wait1.as_secs(), 75 * 60);

    let afternoon_ist = Kolkata.with_ymd_and_hms(2026, 12, 26, 15, 0, 0).unwrap().with_timezone(&Utc);
    let (_, lbl2, _) = next_ist_schedule(afternoon_ist);
    assert_eq!(lbl2, "scheduled_night_ist");

    let late_night_ist = Kolkata.with_ymd_and_hms(2026, 12, 26, 23, 50, 0).unwrap().with_timezone(&Utc);
    let (target3, lbl3, _) = next_ist_schedule(late_night_ist);
    assert_eq!(lbl3, "scheduled_morning_ist");
    assert_eq!(target3.with_timezone(&Kolkata).date_naive(), NaiveDate::from_ymd_opt(2026, 12, 27).unwrap());
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn test_cams_automation_store_secret_preservation_and_view_fields() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join("mf_test_cams_store");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    unsafe {
        std::env::set_var("DATA_DIR", &dir);
        std::env::set_var("ADMIN_USER", "admin");
        std::env::set_var("ADMIN_PASSWORD", "SecretPass123!");
    }

    let inp = UpsertUserCamsSettings {
        enabled: true, imap_host: concat!("imap", ".", "gmail.com").into(), imap_port: 993,
        imap_username: "user@gmail.com".into(), imap_app_password: Some("app_secret_1".into()),
        imap_mailbox: "INBOX".into(), unseen_only: true, max_emails_to_fetch: 3,
        subject_filter: Some("CAS".into()), cams_pan: "abcde1234f".into(),
        cas_pdf_password: Some("pdf_secret_1".into()), vault_password: Some("vault_secret_1".into()),
    };
    let v1 = upsert_user_settings("navjot", &inp).unwrap();
    assert!(v1.has_imap_app_password && v1.has_cas_pdf_password && v1.has_vault_password);
    assert_eq!(v1.cams_pan, "ABCDE1234F");
    assert!(v1.poll_interval_secs >= 30);
    assert_eq!(v1.next_poll_in_secs, next_poll_in_secs());

    let mut inp2 = inp;
    inp2.imap_app_password = None;
    inp2.cas_pdf_password = Some(String::new());
    let v2 = upsert_user_settings("navjot", &inp2).unwrap();
    assert!(v2.has_imap_app_password && v2.has_cas_pdf_password);

    record_sync_outcome("navjot", "Manual: 1 PDF(s), 10 txns (2 new), 0 err(s)");
    let v3 = get_user_view("navjot").unwrap();
    assert!(v3.last_sync_at.is_some());
    assert!(v3.last_sync_status.unwrap().contains("10 txns"));

    let base = CamsAutoConfig::default();
    assert_eq!(base.poll_interval_secs, 900);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_http_nav_health_lifecycle_sse_and_cams_auto_routes() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join("mf_test_nav_cams_http");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    mf_tracker::config_loader::with_isolated_test_config_dir(&dir.join("config"), true);
    unsafe {
        std::env::set_var("DATA_DIR", &dir);
        std::env::set_var("ADMIN_USER", "admin");
        std::env::set_var("ADMIN_PASSWORD", "SecretPass123!");
        std::env::set_var("NAV_MIN_LIFECYCLE_ROWS", "1");
    }
    let nav_p = dir.join("amfi_nav.db");
    let mut nav = init_db(&nav_p).unwrap();
    upsert_nav_batch(&mut nav, &[(122639, "INF879O01027".into(), String::new(), "Parag Parikh".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into())], &[(122639, "2020-01-01".into(), 50.0, None, None)]).unwrap();
    let auth_db = auth::init_auth_db(dir.join("auth.db"), "admin", "SecretPass123!").unwrap();
    let mut st = AppState::new(dir.clone(), nav_p, nav, auth_db).with_vault_provider(Arc::new(SqlCipherVaultProvider { data_dir: dir.clone() }));
    let app_nav_for_seed = st.nav_db.clone();
    let id_prov = Arc::new(auth::SqliteIdentityProvider { auth_db: st.auth_db.clone() });
    st = st.with_identity_provider(id_prov);
    let app = build_api_router(st);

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

    // 2020-01-01 NAV is outside the 100-day window -> guard must reject refresh on partial DB
    assert_eq!(call(&app, "POST", "/api/sync/refresh-lifecycle", Some(tok), None).await.0, StatusCode::BAD_REQUEST);

    // Seed 1 recent NAV row within the 100-day window so the guard allows lifecycle evaluation
    let today_str = mf_tracker::utils::today_configured_tz().format("%Y-%m-%d").to_string();
    {
        let mut n_guard = app_nav_for_seed.lock().unwrap();
        upsert_nav_batch(&mut n_guard, &[(999001, "INF000000001".into(), String::new(), "Recent Fund".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into())], &[(999001, today_str, 100.0, None, None)]).unwrap();
    }
    assert_eq!(call(&app, "POST", "/api/sync/refresh-lifecycle", Some(tok), None).await.1["closed_count"], 1);
    assert_eq!(call(&app, "GET", "/api/health/sync", Some(tok), None).await.1["closed_schemes"], 1);
    let sse = app.clone().oneshot(Request::builder().method("GET").uri("/api/events").header(header::AUTHORIZATION, format!("Bearer {tok}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(sse.status(), StatusCode::OK);

    assert_eq!(call(&app, "POST", "/api/cams-auto/settings", Some(tok), Some(json!({"enabled":true,"imap_username":"u@gmail.com","cams_pan":"abcde1234f"}))).await.1["cams_pan"], "ABCDE1234F");
    assert_eq!(call(&app, "GET", "/api/cams-auto/settings", Some(tok), None).await.1["enabled"], true);
    assert_eq!(call(&app, "POST", "/api/admin/configs/cams_automation", Some(tok), Some(json!({"values":{"enabled":false}}))).await.0, StatusCode::OK);

    unsafe {
        std::env::remove_var("DATA_DIR");
        std::env::remove_var("NAV_MIN_LIFECYCLE_ROWS");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_extract_pdf_attachment_from_multipart_email() {
    let raw_eml = concat!(
        "From: donotreply@camsonline.com\r\n",
        "Subject: Consolidated Account Statement\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"BOUNDARY123\"\r\n\r\n",
        "--BOUNDARY123\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n",
        "Dear Investor, please find your CAS attached.\r\n",
        "--BOUNDARY123\r\nContent-Type: application/pdf; name=\"CAMS_CAS_Dec2026.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"CAMS_CAS_Dec2026.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n\r\n",
        "JVBERi0xLjQKJSBkdW1teSBwZGYK\r\n--BOUNDARY123--\r\n"
    );
    let parsed = mailparse::parse_mail(raw_eml.as_bytes()).expect("Failed parsing sample EML");
    let (fname, bytes) = mf_tracker::cams_automation::extract_pdf_attachment(&parsed, "cams_cas.pdf")
        .expect("Failed extracting PDF attachment");
    assert_eq!(fname, "CAMS_CAS_Dec2026.pdf");
    assert!(bytes.starts_with(b"%PDF-1.4"));
}

#[test]
fn test_deterministic_multi_scheme_isin_stitching_and_hitl_flagging() {
    use mf_tracker::state::NavProvider;
    let dir = std::env::temp_dir().join("mf_test_isin_links");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let nav_p = dir.join("nav.db");
    let mut conn = init_db(&nav_p).unwrap();

    // 1. Non-overlapping successor scheme_code for same ISIN -> auto-stitched ('confirmed')
    upsert_nav_batch(&mut conn, &[
        (102001, "INF879O01027".into(), String::new(), "Old Code Fund".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into()),
        (122639, "INF879O01027".into(), String::new(), "New Code Fund".into(), "Direct".into(), "Growth".into(), "PPFAS".into(), "Equity".into(), "Open".into(), "{}".into()),
    ], &[
        (102001, "2020-01-10".into(), 45.0, None, None),
        (122639, "2026-12-20".into(), 50.0, None, None),
    ]).unwrap();
    let prov = mf_tracker::nav_sync::SqliteNavProvider { nav_db_path: nav_p };
    let res = prov.resolve_scheme_by_isin("INF879O01027").unwrap().unwrap();
    assert_eq!(res.scheme_code, 122639);
    let hists = prov.get_full_nav_histories(&[("INF879O01027".into(), None)]).unwrap();
    assert_eq!(hists["INF879O01027"].len(), 2, "Both predecessor and successor NAV dates must stitch");

    // 2. Overlapping NAV dates across two scheme_codes -> flagged 'pending_review' for HITL
    upsert_nav_batch(&mut conn, &[
        (200001, "INF999O01011".into(), String::new(), "Ambiguous A".into(), "Direct".into(), "Growth".into(), "AMC".into(), "Equity".into(), "Open".into(), "{}".into()),
        (200002, "INF999O01011".into(), String::new(), "Ambiguous B".into(), "Direct".into(), "Growth".into(), "AMC".into(), "Equity".into(), "Open".into(), "{}".into()),
    ], &[
        (200001, "2026-12-20".into(), 100.0, None, None),
        (200002, "2026-12-20".into(), 105.0, None, None),
    ]).unwrap();
    let st: String = conn.query_row("SELECT status FROM scheme_isin_links WHERE isin = 'INF999O01011' LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(st, "pending_review");
    let _ = std::fs::remove_dir_all(&dir);
}
