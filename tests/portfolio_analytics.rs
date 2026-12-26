use chrono::NaiveDate;
use mf_tracker::portfolio::{
    analytics::services::{
        capital_gains::calculate_capital_gains,
        dashboard::calculate_dashboard,
        fifo::PortfolioTxRow,
        history::calculate_portfolio_history,
        nav_lookup::NavSnapshot,
    },
    models::analytics::{GainTerm, PortfolioHistoryParams},
};
use std::collections::{BTreeMap, HashMap};

fn make_tx(
    folio: &str, isin: &str, fund: &str, cat: &str, date: &str,
    tx_type: &str, desc: &str, units: f64, nav: f64, gross: f64, stamp: f64, stt: f64, net: f64,
) -> PortfolioTxRow {
    PortfolioTxRow {
        folio_no: folio.into(), isin: isin.into(), scheme_code: Some(122639),
        fund_name: fund.into(), category: cat.into(), tx_date: date.into(),
        tx_type: tx_type.into(), description: desc.into(), units, nav,
        gross_amount: gross, stamp_duty: stamp, stt, net_amount: net,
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
    by_code.insert(122639, NavSnapshot { latest_nav: 80.0, prev_nav: 79.0 });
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
    by_isin.insert("INF333333333".into(), NavSnapshot { latest_nav: 200.0, prev_nav: 199.0 });
    let cg = calculate_capital_gains(&txs, &HashMap::new(), &by_isin, Some("2024-25"), Some(125_000.0));

    assert_eq!(cg.lots.len(), 3);
    assert_eq!(cg.lots[0].gain_term, GainTerm::LTCG);
    assert_eq!(cg.lots[1].gain_term, GainTerm::STCG);
    assert_eq!(cg.lots[2].gain_term, GainTerm::STCG);
    assert_eq!(cg.tax_harvesting.candidates.len(), 2);
    let harvest_f3 = cg.tax_harvesting.candidates.iter().find(|c| c.folio == "F3").unwrap();
    assert!((harvest_f3.suggested_redeem_units - 50.0).abs() < 1e-4);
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
}
