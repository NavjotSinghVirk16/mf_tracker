use axum::{body::Body, http::{Request, StatusCode, header}};
use http_body_util::BodyExt;
use mf_tracker::{
    auth, build_api_router, nav_sync,
    portfolio::{DirectPortfolioLedgerProvider, SqlCipherVaultProvider, init_user_portfolio_db},
    state::{AppState, CasLedgerTx, PortfolioLedgerProvider},
};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use tower::ServiceExt;

fn sample_cas_tx(date: &str, units: f64, gross: f64, bal: Option<f64>) -> CasLedgerTx {
    CasLedgerTx {
        folio_no: "11517224/19".into(), amc_id: mf_tracker::utils::compute_amc_id("HDFC Mutual Fund"), amc_name: "HDFC Mutual Fund".into(),
        registrar: "CAMS".into(), investor_name: "NAVJOT SINGH".into(),
        pan: "ABCDE1234F".into(), kyc_status: "OK".into(),
        isin: "INF179K01XQ0".into(), scheme_code: Some(118989),
        fund_name: "HDFC Mid-Cap Opportunities Fund".into(), category: "Equity".into(),
        tx_date: date.into(), tx_type: "SIP".into(), description: "SIP".into(),
        units, nav: 200.0, gross_amount: gross, stamp_duty: 0.25, stt: 0.0,
        net_amount: gross - 0.25, balance_units: bal,
    }
}

#[test]
fn test_cas_deduplication_same_day_occurrences_and_undo() {
    let dir = std::env::temp_dir().join("mf_test_cas_dedup");
    let _ = std::fs::remove_dir_all(&dir);
    let key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let mut conn = init_user_portfolio_db(dir.join("p.db"), key).unwrap();
    let ledger = DirectPortfolioLedgerProvider;

    let batch1 = vec![
        sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(25.0)),
        sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(50.0)),
    ];
    let s1 = ledger.import_cas_batch(&mut conn, "jan.pdf", "NAVJOT SINGH", "n@t.com", "2026-01-01", "2026-01-31", b"pdf1", &batch1, "always").unwrap();
    assert_eq!(s1.inserted_count, 2);
    assert_eq!(s1.skipped_duplicates, 0);

    let mut batch2 = batch1;
    batch2.push(sample_cas_tx("2026-02-10", 30.0, 6000.0, Some(75.0)));
    let s2 = ledger.import_cas_batch(&mut conn, "feb.pdf", "NAVJOT SINGH", "n@t.com", "2026-01-01", "2026-02-28", b"pdf2", &batch2, "always").unwrap();
    assert_eq!(s2.inserted_count, 1);
    assert_eq!(s2.skipped_duplicates, 2);

    let unreconciled = ledger.find_unreconciled_holdings(&conn, 0.001).unwrap();
    assert_eq!(unreconciled.len(), 1);
    assert!((unreconciled[0].calculated_units - 80.0).abs() < 1e-4);

    let history = ledger.list_cas_imports(&conn, 25).unwrap();
    assert_eq!(history.len(), 2);
    let (deleted, _, _) = ledger.undo_cas_import(&mut conn, history[0].id).unwrap();
    assert_eq!(deleted, 1);
    assert!(ledger.find_unreconciled_holdings(&conn, 0.001).unwrap().is_empty());

    assert_eq!(mf_tracker::utils::extract_installment_marker("Systematic Investment (18)"), "18");
    assert_eq!(mf_tracker::utils::extract_installment_marker("Installment 14/60"), "14/60");
    let mut bounce = sample_cas_tx("2026-01-12", -25.0, -5000.0, None);
    bounce.tx_type = "Reversal".into();
    bounce.description = "NACH return".into();
    let s_rev = ledger.import_cas_batch(&mut conn, "rev.pdf", "NAVJOT SINGH", "n@t.com", "2026-01-01", "2026-01-31", b"pdf3", &[bounce], "always").unwrap();
    assert_eq!(s_rev.pending_review_count, 1);
    assert_eq!(s_rev.pending_targets.len(), 1);
    let tid = s_rev.pending_targets[0].tx_id;
    ledger.save_review_snapshot(&conn, tid, 2, "image/jpeg", b"fake_jpeg_bytes").unwrap();
    let snap_cnt: i64 = conn.query_row("SELECT COUNT(*) FROM tx_review_snapshots WHERE tx_id = ?1", [tid], |r| r.get(0)).unwrap();
    assert_eq!(snap_cnt, 1);
    assert!(mf_tracker::portfolio::has_ambiguous_transactions(&conn));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_cas_identity_mismatch_guard() {
    let dir = std::env::temp_dir().join("mf_test_cas_mismatch");
    let _ = std::fs::remove_dir_all(&dir);
    let key = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let mut conn = init_user_portfolio_db(dir.join("p.db"), key).unwrap();
    let ledger = DirectPortfolioLedgerProvider;

    let batch = vec![sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(25.0))];
    ledger.import_cas_batch(&mut conn, "a.pdf", "NAVJOT SINGH", "n@example.com", "2026-01-01", "2026-01-31", b"pdf", &batch, "always").unwrap();

    let ok = ledger.detect_identity_mismatches(&conn, "Navjot Singh", "n@example.com", "NAVJOT   SINGH", "n@example.com", &["abcde1234f".into()]);
    assert!(ok.is_empty());

    let prior_match = ledger.detect_identity_mismatches(&conn, "Navjot", "n@example.com", "NAVJOT SINGH", "n@example.com", &["abcde1234f".into()]);
    assert_eq!(prior_match.len(), 1);
    assert_eq!(prior_match[0].field_key, "name");
    assert!(prior_match[0].matches_prior_cas);

    let bad = ledger.detect_identity_mismatches(&conn, "Navjot Singh", "n@example.com", "RAHUL SHARMA", "other@example.com", &["ZZZZZ9999Z".into()]);
    assert_eq!(bad.len(), 3);
    assert!(!bad[0].matches_prior_cas);
    let _ = std::fs::remove_dir_all(&dir);
}

fn build_multipart_pdf(boundary: &str, file_name: &str, pdf_bytes: &[u8], confirm: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/pdf\r\n\r\n").as_bytes());
    out.extend_from_slice(pdf_bytes);
    out.extend_from_slice(b"\r\n");
    if confirm {
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"confirm_mismatch\"\r\n\r\ntrue\r\n").as_bytes());
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

static CAS_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[tokio::test]
async fn test_http_cas_upload_mismatch_and_undo_routes() {
    let _guard = CAS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join("mf_test_cas_http");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mock_bin = dir.join("mock_casparser.sh");
    let mock_json = r#"{"statement_period":{"from":"2026-01-01","to":"2026-01-31"},"investor_info":{"name":"OTHER PERSON","email":"o@t.com"},"folios":[{"folio":"991122","amc":"PPFAS","PAN":"ABCDE1234F","KYC":"OK","PANKYC":"OK","schemes":[{"scheme":"Parag Parikh Flexi Cap","isin":"INF879O01027","amfi":"122639","type":"EQUITY","transactions":[{"date":"2026-01-15","description":"SIP","amount":5000.0,"units":50.0,"nav":100.0,"balance":50.0,"type":"PURCHASE_SIP"}]}]}]}"#;
    std::fs::write(&mock_bin, format!("#!/bin/sh\nout=\"\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = \"-o\" ] && out=\"$2\"; shift; done\ncat <<'EOF'>\"$out\"\n{mock_json}\nEOF\n")).unwrap();
    std::fs::set_permissions(&mock_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    unsafe { std::env::set_var("CASPARSER_BIN", &mock_bin); }

    let nav_p = dir.join("amfi_nav.db");
    let nav = nav_sync::init_db(&nav_p).unwrap();
    let auth_db = auth::init_auth_db(dir.join("auth.db"), "admin", "RootPass123!").unwrap();
    let mut st = AppState::new(dir.clone(), nav_p.clone(), nav, auth_db)
        .with_vault_provider(std::sync::Arc::new(SqlCipherVaultProvider { data_dir: dir.clone() }))
        .with_portfolio_ledger_provider(std::sync::Arc::new(DirectPortfolioLedgerProvider))
        .with_nav_provider(std::sync::Arc::new(nav_sync::SqliteNavProvider { nav_db_path: nav_p }));
    let id_prov = std::sync::Arc::new(auth::SqliteIdentityProvider { auth_db: st.auth_db.clone() });
    st = st.with_identity_provider(id_prov);
    let app = build_api_router(st);

    let reg_res = app.clone().oneshot(Request::builder().method("POST").uri("/api/auth/register").header(header::CONTENT_TYPE, "application/json").body(Body::from(json!({"user_id":"navjot","display_name":"Navjot Singh","email":"n@t.com","password":"StrongPass123!"}).to_string())).unwrap()).await.unwrap();
    let tok = serde_json::from_slice::<Value>(&reg_res.into_body().collect().await.unwrap().to_bytes()).unwrap()["token"].as_str().unwrap().to_string();

    let up1 = app.clone().oneshot(Request::builder().method("POST").uri("/api/cas/upload").header(header::AUTHORIZATION, format!("Bearer {tok}")).header(header::CONTENT_TYPE, "multipart/form-data; boundary=BND").body(Body::from(build_multipart_pdf("BND", "cas.pdf", b"%PDF-1.4", false))).unwrap()).await.unwrap();
    let v1: Value = serde_json::from_slice(&up1.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(v1["requires_confirmation"], true);

    let up2 = app.clone().oneshot(Request::builder().method("POST").uri("/api/cas/upload").header(header::AUTHORIZATION, format!("Bearer {tok}")).header(header::CONTENT_TYPE, "multipart/form-data; boundary=BND").body(Body::from(build_multipart_pdf("BND", "cas.pdf", b"%PDF-1.4", true))).unwrap()).await.unwrap();
    let v2: Value = serde_json::from_slice(&up2.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(v2["inserted_count"], 1);

    let list_res = app.clone().oneshot(Request::builder().method("GET").uri("/api/cas/imports").header(header::AUTHORIZATION, format!("Bearer {tok}")).body(Body::empty()).unwrap()).await.unwrap();
    let imports: Value = serde_json::from_slice(&list_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let imp_id = imports[0]["id"].as_i64().unwrap();

    let del_res = app.clone().oneshot(Request::builder().method("DELETE").uri(format!("/api/cas/imports/{imp_id}")).header(header::AUTHORIZATION, format!("Bearer {tok}")).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(del_res.status(), StatusCode::OK);
    unsafe { std::env::remove_var("CASPARSER_BIN"); }
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================================
// CRITICAL BUSINESS LOGIC INVARIANT — DO NOT WEAKEN OR MODIFY ASSERTIONS
// Guards partial-CAS OPENING_BALANCE synthesis, gap delta math, and auto-purge.
// ============================================================================
#[test]
#[allow(non_snake_case)]
fn CRITICAL_INVARIANT_partial_cas_opening_balance_and_auto_purge() {
    use mf_tracker::portfolio::{NavSnapshot, calculate_dashboard};
    use mf_tracker::state::{NavProvider, NavSnapshotInfo, ResolvedSchemeInfo};
    use std::collections::{BTreeMap, HashMap};

    struct DummyNav;
    impl NavProvider for DummyNav {
        fn resolve_scheme_by_isin(&self, _: &str) -> Result<Option<ResolvedSchemeInfo>, String> { Ok(None) }
        fn get_nav_snapshots(&self, _: &[i64], _: &[String]) -> Result<(HashMap<i64, NavSnapshotInfo>, HashMap<String, NavSnapshotInfo>), String> { Ok((HashMap::new(), HashMap::new())) }
        fn get_full_nav_histories(&self, _: &[(String, Option<i64>)]) -> Result<HashMap<String, BTreeMap<chrono::NaiveDate, f64>>, String> { Ok(HashMap::new()) }
        fn compute_missing_nav_ranges(&self, _: &[(String, Option<i64>, String)], _: chrono::NaiveDate) -> Result<Vec<(chrono::NaiveDate, chrono::NaiveDate)>, String> { Ok(Vec::new()) }
    }

    let dir = std::env::temp_dir().join("mf_critical_partial_cas");
    let _ = std::fs::remove_dir_all(&dir);
    let key = "2222222222222222222222222222222222222222222222222222222222222222";
    let mut conn = init_user_portfolio_db(dir.join("p.db"), key).unwrap();
    let ledger = DirectPortfolioLedgerProvider;

    // 1. Seed partial-period CAS: open=40u (cost 4000), period buy=10u (cost 1500), close=50u
    let partial_rows = vec![
        CasLedgerTx {
            folio_no: "F99".into(), amc_id: 0, amc_name: "PPFAS".into(), registrar: "CAMS".into(), investor_name: "USER".into(),
            pan: "ABCDE1234F".into(), kyc_status: "OK".into(), isin: "INF879O01027".into(), scheme_code: Some(122639),
            fund_name: "Parag Parikh Flexi Cap".into(), category: "Equity".into(), tx_date: "2026-03-31".into(),
            tx_type: "OPENING_BALANCE".into(), description: "Opening".into(), units: 40.0, nav: 100.0,
            gross_amount: 4000.0, stamp_duty: 0.0, stt: 0.0, net_amount: 4000.0, balance_units: Some(40.0),
        },
        sample_cas_tx("2026-04-15", 10.0, 1500.0, Some(50.0)),
    ];
    let mut fixed = partial_rows;
    fixed[1].folio_no = "F99".into();
    fixed[1].isin = "INF879O01027".into();
    ledger.import_cas_batch(&mut conn, "fy26.pdf", "USER", "", "2026-04-01", "2026-12-21", b"p1", &fixed, "always").unwrap();

    let txs = mf_tracker::portfolio::PortfolioTxRow {
        folio_no: "F99".into(), amc_name: "PPFAS".into(), isin: "INF879O01027".into(), scheme_code: Some(122639),
        fund_name: "Parag Parikh Flexi Cap".into(), category: "Equity".into(), tx_date: "2026-03-31".into(),
        tx_type: "OPENING_BALANCE".into(), description: "Opening".into(), units: 40.0, nav: 100.0,
        gross_amount: 4000.0, stamp_duty: 0.0, stt: 0.0, net_amount: 4000.0, balance_units: Some(40.0),
        tx_fingerprint: String::new(), reversed_tx_fingerprint: None,
    };
    let mut snaps = HashMap::new();
    snaps.insert("INF879O01027".into(), NavSnapshot { latest_nav: 160.0, prev_nav: 158.0, latest_nav_date: Some("2026-12-21".into()) });
    let d1 = calculate_dashboard(&[txs], &HashMap::new(), &snaps);
    assert!(d1.has_partial_history, "Partial CAS with OPENING_BALANCE must flag has_partial_history");
    assert!((d1.overall_current_value - 6400.0).abs() < 1e-2);

    // 2. Importing real historical transactions on/before 2026-03-31 must auto-purge OPENING_BALANCE
    let mut hist_tx = sample_cas_tx("2025-06-10", 40.0, 4000.0, Some(40.0));
    hist_tx.folio_no = "F99".into();
    hist_tx.isin = "INF879O01027".into();
    ledger.import_cas_batch(&mut conn, "hist.pdf", "USER", "", "2025-01-01", "2026-03-31", b"p2", &[hist_tx], "always").unwrap();

    let ob_left: i64 = conn.query_row("SELECT COUNT(*) FROM transactions WHERE tx_type = 'OPENING_BALANCE'", [], |r| r.get(0)).unwrap();
    assert_eq!(ob_left, 0, "OPENING_BALANCE must be auto-deleted once real prior history is imported");

    // 3. End-to-end casparser JSON -> process_and_import_cams_pdf with open/close/valuation.cost
    let _guard = CAS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mock_bin = dir.join("mock_partial_casparser.sh");
    let partial_json = r#"{"statement_period":{"from":"01-Apr-2026","to":"21-Dec-2026"},"investor_info":{"name":"USER","email":"u@t.com"},"folios":[{"folio":"F88","amc":"PPFAS","PAN":"ABCDE1234F","KYC":"OK","PANKYC":"OK","schemes":[{"scheme":"Parag Parikh Flexi Cap","isin":"INF879O01027","amfi":"122639","type":"EQUITY","open":"40.0","close":"50.0","close_calculated":"50.0","valuation":{"cost":"5500.0"},"transactions":[{"date":"2026-04-15","description":"SIP","amount":1500.0,"units":10.0,"nav":150.0,"balance":50.0,"type":"PURCHASE_SIP"}]}]}]}"#;
    std::fs::write(&mock_bin, format!("#!/bin/sh\nout=\"\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = \"-o\" ] && out=\"$2\"; shift; done\ncat << 'EOF' > \"$out\"\n{partial_json}\nEOF\n")).unwrap();
    std::fs::set_permissions(&mock_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    unsafe { std::env::set_var("CASPARSER_BIN", &mock_bin); }

    let out = mf_tracker::cas_ingest::process_and_import_cams_pdf(&DummyNav, &ledger, &mut conn, "partial.pdf", b"pdf_part", None, "USER", "u@t.com", true, "always").unwrap();
    match out {
        mf_tracker::cas_ingest::CasImportOutcome::Imported(rep) => {
            assert_eq!(rep.summary.inserted_count, 2, "Must insert 1 real SIP + 1 OPENING_BALANCE");
            assert_eq!(rep.scheme_meta.len(), 1);
            assert!(rep.scheme_meta[0].pdf_math_ok);
            assert!((rep.scheme_meta[0].pre_period_cost.unwrap() - 4000.0).abs() < 1e-2, "Pre-period cost must be valuation.cost (5500) - period buy (1500) = 4000");
        }
        _ => panic!("Expected Imported outcome"),
    }
    unsafe { std::env::remove_var("CASPARSER_BIN"); }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_parse_casparser_json_with_string_and_float_fields() {
    let sample_json = r#"{"statement_period":{"from":"01-Apr-2024","to":"20-Dec-2026"},"investor_info":{"name":"NAVJOT SINGH","email":null,"mobile":null},"folios":[{"folio":"11517224 / 19","amc":"HDFC Mutual Fund","PAN":"ABCDE1234F","KYC":"OK","PANKYC":"OK","schemes":[{"scheme":"HDFC Mid-Cap Opportunities Fund - Direct Plan - Growth Option","isin":"INF179K01XQ0","amfi":"118989","type":"EQUITY","transactions":[{"date":"2024-11-18","description":"Systematic Investment (18)","amount":"4999.75","units":"25.1234","nav":"199.0077","balance":"25.1234","type":"PURCHASE_SIP","dividend_rate":null},{"date":"2024-11-18","description":"*** Stamp Duty ***","amount":"0.25","units":null,"nav":null,"balance":null,"type":"STAMP_DUTY_TAX","dividend_rate":null}]}]}]}"#;
    let parsed = mf_tracker::cas_ingest::parse_casparser_json(sample_json).expect("Failed parsing casparser JSON");
    assert_eq!(parsed.statement_from, "2024-04-01");
    assert_eq!(parsed.statement_to, "2026-12-20");
    assert_eq!(parsed.investor_name, "NAVJOT SINGH");
    assert_eq!(parsed.transactions.len(), 1);
    let tx = &parsed.transactions[0];
    assert_eq!(tx.folio_no, "11517224 / 19");
    assert_eq!(tx.scheme_code, Some(118989));
    assert_eq!(tx.tx_type, "SIP");
    assert!((tx.gross_amount - 5000.00).abs() < 1e-6);
    assert!((tx.stamp_duty - 0.25).abs() < 1e-6);
    assert!((tx.net_amount - 4999.75).abs() < 1e-6);
}

#[test]
fn test_casparser_stt_pairing_reversals_and_zsip_filtering() {
    let json = r#"{"statement_period":{"from":"01/01/2026","to":"31/03/2026"},"investor_info":{"name":"TEST USER"},"folios":[{"folio":"778899","amc":"SBI Mutual Fund","PAN":"AAAAA0000A","KYC":"OK","PANKYC":"OK","schemes":[{"scheme":"SBI Small Cap Fund - Direct Growth","isin":"INF200K01T51","amfi":"125497","type":"EQUITY","transactions":[{"date":"10-Jan-2026","description":"Zero Balance SIP","amount":0,"units":0,"nav":0,"type":"MISC"},{"date":"15-Jan-2026","description":"SIP Purchase","amount":5000.0,"units":25.0,"nav":200.0,"type":"PURCHASE_SIP"},{"date":"18-Jan-2026","description":"Payment not received - NACH return","amount":-5000.0,"units":-25.0,"nav":200.0,"type":"REDEMPTION"},{"date":"20-Feb-2026","description":"Redemption","amount":-10000.0,"units":-45.0,"nav":222.2222,"type":"REDEMPTION"},{"date":"20-Feb-2026","description":"STT Paid","amount":1.0,"units":null,"nav":null,"type":"STT_TAX"}]}]}]}"#;
    let parsed = mf_tracker::cas_ingest::parse_casparser_json(json).unwrap();
    assert_eq!(parsed.transactions.len(), 3);
    assert_eq!(parsed.transactions[1].tx_type, "Reversal");
    assert!((parsed.transactions[2].stt - 1.0).abs() < 1e-6);
    assert!((parsed.transactions[2].net_amount - (-9999.0)).abs() < 1e-6);
}
