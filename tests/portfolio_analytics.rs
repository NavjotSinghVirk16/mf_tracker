use chrono::NaiveDate;
use mf_tracker::portfolio::{
    GainTerm, NavSnapshot, PortfolioHistoryParams, PortfolioTxRow, calculate_capital_gains,
    calculate_dashboard, calculate_portfolio_history,
};
use std::collections::{BTreeMap, HashMap};

fn make_tx(
    folio: &str, isin: &str, fund: &str, cat: &str, date: &str,
    tx_type: &str, desc: &str, units: f64, nav: f64, gross: f64, stamp: f64, stt: f64, net: f64,
) -> PortfolioTxRow {
    PortfolioTxRow {
        folio_no: folio.into(), amc_name: String::new(), isin: isin.into(), scheme_code: Some(122639),
        fund_name: fund.into(), category: cat.into(), tx_date: date.into(),
        tx_type: tx_type.into(), description: desc.into(), units, nav,
        gross_amount: gross, stamp_duty: stamp, stt, net_amount: net, balance_units: None,
        tx_fingerprint: String::new(), reversed_tx_fingerprint: None,
    }
}

#[test]
fn test_dashboard_fifo_reversals_dividends_and_exited_funds() {
    let txs = vec![
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2024-01-10", "SIP", "SIP", 100.0, 50.0, 5000.0, 0.25, 0.0, 4999.75),
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2024-02-10", "SIP", "SIP", 50.0, 60.0, 3000.0, 0.15, 0.0, 2999.85),
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2024-02-14", "Reversal", "NACH return", -50.0, 60.0, -3000.0, 0.0, 0.0, -3000.0),
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2024-06-10", "Redemption", "Redemption", -40.0, 75.0, -3000.0, 0.0, 1.0, -2999.0),
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2024-08-01", "DIVIDEND", "IDCW Payout", 0.0, 0.0, 250.0, 0.0, 0.0, 250.0),
        make_tx("F2", "INF200K01T51", "SBI Small Cap", "Equity", "2024-01-05", "Purchase", "Purchase", 10.0, 100.0, 1000.0, 0.0, 0.0, 1000.0),
        make_tx("F2", "INF200K01T51", "SBI Small Cap", "Equity", "2024-05-05", "Redemption", "Full Exit", -10.0, 120.0, -1200.0, 0.0, 0.0, -1200.0),
    ];
    let mut by_code = HashMap::new();
    by_code.insert(122639, NavSnapshot { latest_nav: 80.0, prev_nav: 79.0, latest_nav_date: Some("2026-12-20".into()) });
    let dash = calculate_dashboard(&txs, &by_code, &HashMap::new());

    assert_eq!(dash.funds.len(), 1);
    assert_eq!(dash.exited_funds.len(), 1);
    let active = &dash.funds[0];
    assert!((active.active_units - 60.0).abs() < 1e-4);
    assert!((active.amount_invested - 3000.0).abs() < 1e-2);
    assert!((active.current_value - 4800.0).abs() < 1e-2);
    assert!((active.unrealised_gain - 1800.0).abs() < 1e-2);
    assert!((active.realised_gain - 1249.0).abs() < 1e-2);
    assert!((active.todays_gain - 60.0).abs() < 1e-2);
    assert!((dash.exited_funds[0].realised_gain - 200.0).abs() < 1e-2);
}

#[test]
fn test_capital_gains_sec_111a_112a_50aa_and_harvest_fifo_safeguard() {
    let txs = vec![
        make_tx("F1", "INF111111111", "Equity Alpha", "Equity", "2023-01-10", "Purchase", "Buy 1", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0),
        make_tx("F1", "INF111111111", "Equity Alpha", "Equity", "2025-01-05", "Purchase", "Buy 2", 100.0, 150.0, 15000.0, 0.0, 0.0, 15000.0),
        make_tx("F1", "INF111111111", "Equity Alpha", "Equity", "2025-02-10", "Redemption", "Sell 120u", -120.0, 200.0, -24000.0, 0.0, 2.0, -23998.0),
        make_tx("F2", "INF222222222", "Debt Liquid", "Debt", "2023-05-01", "Purchase", "Post-Apr23 Debt", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0),
        make_tx("F2", "INF222222222", "Debt Liquid", "Debt", "2025-02-15", "Redemption", "Sell Debt", -50.0, 115.0, -5750.0, 0.0, 0.0, -5750.0),
        make_tx("F3", "INF333333333", "Harvest Fund", "Equity", "2022-01-01", "Purchase", "Old LTCG Lot", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0),
        make_tx("F3", "INF333333333", "Harvest Fund", "Equity", "2026-12-01", "Purchase", "Recent STCG Lot", 50.0, 180.0, 9000.0, 0.0, 0.0, 9000.0),
    ];
    let mut by_isin = HashMap::new();
    by_isin.insert("INF333333333".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0, latest_nav_date: Some("2026-12-20".into()) });
    let cg = calculate_capital_gains(&txs, &HashMap::new(), &by_isin, Some("2024-25"), Some(125_000.0));

    assert_eq!(cg.lots.len(), 3);
    assert_eq!(cg.lots[0].gain_term, GainTerm::LTCG);
    assert_eq!(cg.lots[1].gain_term, GainTerm::STCG);
    assert_eq!(cg.lots[2].gain_term, GainTerm::STCG);
    assert_eq!(cg.tax_harvesting.candidates.len(), 2);
    let harvest_f3 = cg.tax_harvesting.candidates.iter().find(|c| c.folio == "F3").unwrap();
    assert!((harvest_f3.suggested_redeem_units - 50.0).abs() < 1e-4);

    // Underwater front LTCG lot blocks profitable LTCG lot behind it until user opts in
    let loss_block_txs = vec![
        make_tx("F9", "INF999999999", "Loss Block Fund", "Equity", "2022-01-01", "Purchase", "Underwater Lot", 10.0, 250.0, 2500.0, 0.0, 0.0, 2500.0),
        make_tx("F9", "INF999999999", "Loss Block Fund", "Equity", "2023-01-01", "Purchase", "Profitable Lot", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0),
    ];
    let mut b_nav = HashMap::new();
    b_nav.insert("INF999999999".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0, latest_nav_date: Some("2026-12-20".into()) });
    let cg_blocked = mf_tracker::portfolio::calculate_capital_gains_with_options(&loss_block_txs, &HashMap::new(), &b_nav, None, Some(125_000.0), Some(1000.0), &[]);
    assert!(cg_blocked.tax_harvesting.candidates.is_empty(), "Must stop before underwater front tranche by default");
    assert_eq!(cg_blocked.tax_harvesting.blocked_loss_tranches.len(), 1);
    assert_eq!(cg_blocked.tax_harvesting.blocked_loss_tranches[0].estimated_loss, 500.0);
    assert_eq!(cg_blocked.tax_harvesting.blocked_loss_tranches[0].unlocked_ltcg_gain, 5000.0);
    assert_eq!(cg_blocked.tax_harvesting.blocked_loss_tranches[0].net_harvestable_gain, 4500.0);
    assert_eq!(cg_blocked.tax_harvesting.remaining_exemption_headroom, 124_000.0);

    let cg_opted = mf_tracker::portfolio::calculate_capital_gains_with_options(&loss_block_txs, &HashMap::new(), &b_nav, None, Some(125_000.0), Some(0.0), &["F9|INF999999999".into()]);
    assert_eq!(cg_opted.tax_harvesting.candidates.len(), 2, "Opt-in must include underwater front lot + profitable lot");
    assert_eq!(cg_opted.tax_harvesting.recommended_harvest_gain, 4500.0);
}

#[test]
fn test_portfolio_history_daily_weekly_monthly_and_filters() {
    let txs = vec![
        make_tx("F1", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2026-01-05", "Purchase", "Buy", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0),
        make_tx("F2", "INF222222222", "HDFC Liquid", "Debt", "2026-01-05", "Purchase", "Buy", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0),
    ];
    let mut hists = HashMap::new();
    let mut eq_nav = BTreeMap::new();
    eq_nav.insert(NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(), 100.0);
    eq_nav.insert(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(), 110.0);
    eq_nav.insert(NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(), 120.0);
    hists.insert("INF879O01027".into(), eq_nav);

    let daily = calculate_portfolio_history(&txs, &hists, &PortfolioHistoryParams {
        category: Some("Equity".into()),
        to: Some("2026-02-10".into()),
        interval: Some("daily".into()),
        ..Default::default()
    }).unwrap();
    assert_eq!(daily.available_funds.len(), 1);
    assert!((daily.summary.ending_value - 12000.0).abs() < 1e-2);

    let monthly = calculate_portfolio_history(&txs, &hists, &PortfolioHistoryParams {
        category: Some("Equity".into()),
        to: Some("2026-02-10".into()),
        interval: Some("monthly".into()),
        ..Default::default()
    }).unwrap();
    assert_eq!(monthly.applied_interval, "monthly");
    assert_eq!(monthly.series.len(), 2);

    let weekly_slice = calculate_portfolio_history(&txs, &hists, &PortfolioHistoryParams {
        category: Some("Equity".into()),
        to: Some("2026-02-10".into()),
        period: Some("1W".into()),
        ..Default::default()
    }).unwrap();
    assert_eq!(weekly_slice.summary.start_date, "2026-02-03");

    let ten_yr = calculate_portfolio_history(&txs, &hists, &PortfolioHistoryParams {
        category: Some("Equity".into()),
        to: Some("2026-02-10".into()),
        period: Some("10Y".into()),
        ..Default::default()
    }).unwrap();
    assert_eq!(ten_yr.summary.start_date, "2026-01-05");
    assert!(!ten_yr.summary.ending_is_annualized, "36-day holding must use Modified Dietz simple return under simple_under_1y");
    assert!((ten_yr.summary.ending_xirr - 20.0).abs() < 0.05);
}

// ============================================================================
// CRITICAL BUSINESS LOGIC INVARIANT — DO NOT WEAKEN OR MODIFY ASSERTIONS
// 1. Same-day Purchase MUST sort before same-day Redemption in SQLite FIFO load.
// 2. Tax-Harvesting MUST skip incomplete funds (OPENING_BALANCE or unit gap)
//    while still recommending intact LTCG-eligible equity funds.
// ============================================================================
#[test]
#[allow(non_snake_case)]
fn CRITICAL_INVARIANT_same_day_fifo_ordering_and_harvest_safety() {
    use mf_tracker::portfolio::{
        ManualTransactionInput, create_manual_transaction, init_user_portfolio_db,
    };

    // 1. Verify SQLite FIFO ordering puts same-day Buy (units > 0) before same-day Sell (units < 0)
    let dir = std::env::temp_dir().join("mf_critical_sameday_fifo");
    let _ = std::fs::remove_dir_all(&dir);
    let key = "3333333333333333333333333333333333333333333333333333333333333333";
    let mut conn = init_user_portfolio_db(dir.join("p.db"), key).unwrap();

    // Insert Sell FIRST in DB on 2026-01-10, then Buy SECOND on the exact same date
    create_manual_transaction(&mut conn, &ManualTransactionInput {
        folio_no: "F1".into(), amc_name: "PPFAS".into(), isin: "INF879O01027".into(),
        fund_name: "Parag Parikh".into(), category: "Equity".into(), tx_date: "2026-01-10".into(),
        tx_type: "Redemption".into(), description: "Same-day Sell".into(), units: 40.0, nav: 100.0,
        gross_amount: 4000.0, stamp_duty: 0.0, stt: 0.0,
    }).unwrap();
    create_manual_transaction(&mut conn, &ManualTransactionInput {
        folio_no: "F1".into(), amc_name: "PPFAS".into(), isin: "INF879O01027".into(),
        fund_name: "Parag Parikh".into(), category: "Equity".into(), tx_date: "2026-01-10".into(),
        tx_type: "Purchase".into(), description: "Same-day Buy".into(), units: 100.0, nav: 100.0,
        gross_amount: 10000.0, stamp_duty: 0.0, stt: 0.0,
    }).unwrap();

    let mut stmt = conn.prepare(
        "SELECT t.units FROM transactions t ORDER BY t.tx_date ASC, CASE WHEN t.units > 0 THEN 0 WHEN t.units = 0 THEN 1 ELSE 2 END ASC, t.id ASC"
    ).unwrap();
    let ordered_units: Vec<f64> = stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
    assert_eq!(ordered_units, vec![100.0, -40.0], "Same-day buy MUST precede same-day sell");
    let _ = std::fs::remove_dir_all(&dir);

    // 2. Verify Tax-Harvesting skips OPENING_BALANCE & unit-gap funds, but harvests intact funds
    let mut partial_ob = make_tx("F1", "INF111111111", "Partial OB Fund", "Equity", "2022-01-01", "OPENING_BALANCE", "OB", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0);
    partial_ob.balance_units = Some(100.0);

    let mut gap_fund = make_tx("F2", "INF222222222", "Gap Redemption Fund", "Equity", "2022-01-01", "Purchase", "Buy", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0);
    gap_fund.balance_units = Some(60.0); // 40u unrecorded redemption gap!

    let mut intact_fund = make_tx("F3", "INF333333333", "Intact Equity Fund", "Equity", "2022-01-01", "Purchase", "Buy", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0);
    intact_fund.balance_units = Some(50.0);

    let mut navs = HashMap::new();
    navs.insert("INF111111111".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0, latest_nav_date: Some("2026-12-20".into()) });
    navs.insert("INF222222222".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0, latest_nav_date: Some("2026-12-20".into()) });
    navs.insert("INF333333333".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0, latest_nav_date: Some("2026-12-20".into()) });

    let cg = calculate_capital_gains(&[partial_ob, gap_fund, intact_fund], &HashMap::new(), &navs, None, Some(125_000.0));
    assert_eq!(cg.tax_harvesting.candidates.len(), 1, "ONLY intact fund may be suggested for tax harvesting");
    assert_eq!(cg.tax_harvesting.candidates[0].isin, "INF333333333");

    // 3. Verify Pre-Apr 2023 Debt & Hybrid (> 24 months post July 23, 2024 reform = LTCG)
    let legacy_debt_buy = make_tx("F4", "INF444444444", "Legacy Debt", "Debt", "2022-01-10", "Purchase", "Buy", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0);
    let legacy_debt_sell = make_tx("F4", "INF444444444", "Legacy Debt", "Debt", "2024-08-15", "Redemption", "Sell >24m post-reform", -100.0, 120.0, -12000.0, 0.0, 0.0, -12000.0);
    let hybrid_buy = make_tx("F5", "INF555555555", "Balanced Hybrid", "Hybrid", "2023-06-01", "Purchase", "Buy", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0);
    let hybrid_sell = make_tx("F5", "INF555555555", "Balanced Hybrid", "Hybrid", "2025-07-01", "Redemption", "Sell >24m Hybrid", -100.0, 130.0, -13000.0, 0.0, 0.0, -13000.0);
    let all_tax_txs = [legacy_debt_buy, legacy_debt_sell, hybrid_buy, hybrid_sell];
    let cg_tax = calculate_capital_gains(&all_tax_txs, &HashMap::new(), &HashMap::new(), Some("2024-25"), None);
    assert_eq!(cg_tax.lots.len(), 1);
    assert_eq!(cg_tax.lots[0].gain_term, GainTerm::LTCG, "Pre-Apr 2023 Debt sold >24m after Jul 23, 2024 must be LTCG");
    let cg_hyb = calculate_capital_gains(&all_tax_txs, &HashMap::new(), &HashMap::new(), Some("2025-26"), None);
    assert_eq!(cg_hyb.lots[0].gain_term, GainTerm::LTCG, "Hybrid fund held >24m must be LTCG");
}

#[test]
fn test_generate_portfolio_xlsx_produces_valid_workbook() {
    let txs = vec![make_tx("12345/67", "INF879O01027", "Parag Parikh Flexi Cap", "Equity", "2026-12-01", "SIP", "SIP", 50.0, 100.0, 5000.0, 0.25, 0.0, 4999.75)];
    let mut hists = HashMap::new();
    let mut navs = BTreeMap::new();
    navs.insert(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 100.0);
    navs.insert(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), 105.0);
    hists.insert("INF879O01027".to_string(), navs);
    let bytes = mf_tracker::portfolio::generate_portfolio_xlsx(&txs, &hists, Some("2026-12-01"), Some("2026-12-15")).unwrap();
    assert!(bytes.len() > 2000);
    assert_eq!(&bytes[0..2], b"PK");
}
