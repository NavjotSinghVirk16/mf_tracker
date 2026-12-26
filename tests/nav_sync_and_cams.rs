use chrono::{NaiveDate, TimeZone, Utc};
use chrono_tz::Asia::Kolkata;
use mf_tracker::{
    cams_automation::{
        config::CamsAutoConfig,
        repository::store::{UpsertUserCamsSettings, get_user_view, record_sync_outcome, upsert_user_settings},
        services::sync::next_poll_in_secs,
    },
    nav_sync::services::{
        fetcher::{build_amfi_history_url, validate_amfi_payload},
        parser::parse_amfi_text_with_ceiling,
        scheduler::next_ist_schedule,
    },
};

#[test]
fn test_amfi_payload_validation_and_semicolon_parser() {
    assert!(!validate_amfi_payload("   \n  ").unwrap());
    assert!(!validate_amfi_payload("No data found on the basis of selected parameters").unwrap());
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

#[test]
fn test_cams_automation_store_secret_preservation_and_view_fields() {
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
