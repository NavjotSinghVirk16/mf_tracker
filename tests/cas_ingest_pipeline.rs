use mf_tracker::{
    cas_ingest::repository::cas_store::{
        CasTransactionInput, detect_cas_identity_mismatches, find_unreconciled_holdings,
        import_cas_transactions_named, list_cas_imports, undo_cas_import_by_id,
    },
    portfolio::vault::provider::init_user_portfolio_db,
};

fn sample_cas_tx(date: &str, units: f64, gross: f64, bal: Option<f64>) -> CasTransactionInput {
    CasTransactionInput {
        folio_no: "11517224/19".into(), amc_name: "HDFC Mutual Fund".into(),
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

    let batch1 = vec![
        sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(25.0)),
        sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(50.0)),
    ];
    let s1 = import_cas_transactions_named(&mut conn, "jan.pdf", "2026-01-01", "2026-01-31", b"pdf1", &batch1).unwrap();
    assert_eq!(s1.inserted_count, 2);
    assert_eq!(s1.skipped_duplicates, 0);

    let mut batch2 = batch1;
    batch2.push(sample_cas_tx("2026-02-10", 30.0, 6000.0, Some(75.0)));
    let s2 = import_cas_transactions_named(&mut conn, "feb.pdf", "2026-01-01", "2026-02-28", b"pdf2", &batch2).unwrap();
    assert_eq!(s2.inserted_count, 1);
    assert_eq!(s2.skipped_duplicates, 2);

    let unreconciled = find_unreconciled_holdings(&conn).unwrap();
    assert_eq!(unreconciled.len(), 1);
    assert!((unreconciled[0].calculated_units - 80.0).abs() < 1e-4);

    let history = list_cas_imports(&conn).unwrap();
    assert_eq!(history.len(), 2);
    let (deleted, _, _) = undo_cas_import_by_id(&mut conn, history[0].id).unwrap();
    assert_eq!(deleted, 1);
    assert!(find_unreconciled_holdings(&conn).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn test_cas_identity_mismatch_guard() {
    let dir = std::env::temp_dir().join("mf_test_cas_mismatch");
    let _ = std::fs::remove_dir_all(&dir);
    let key = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    let mut conn = init_user_portfolio_db(dir.join("p.db"), key).unwrap();

    let batch = vec![sample_cas_tx("2026-01-10", 25.0, 5000.0, Some(25.0))];
    import_cas_transactions_named(&mut conn, "a.pdf", "2026-01-01", "2026-01-31", b"pdf", &batch).unwrap();

    let ok = detect_cas_identity_mismatches(&conn, "Navjot Singh", "n@example.com", "NAVJOT   SINGH", "n@example.com", &["abcde1234f".into()]);
    assert!(ok.is_empty());

    let bad = detect_cas_identity_mismatches(&conn, "Navjot Singh", "n@example.com", "RAHUL SHARMA", "other@example.com", &["ZZZZZ9999Z".into()]);
    assert_eq!(bad.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}
