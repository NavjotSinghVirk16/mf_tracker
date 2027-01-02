use super::{capital_gains::indian_financial_year, fifo::*, xirr_solver::{ReturnHorizonMode, compute_horizon_return}};
use crate::portfolio::{config::PortfolioConfig, models::analytics::{ChartFundOption, PortfolioHistoryParams, PortfolioHistoryPoint, PortfolioHistoryResponse, PortfolioHistorySummary}};
use crate::utils::{round2, round4};
use chrono::{Datelike, NaiveDate, Weekday};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn calculate_portfolio_history(
    transactions: &[PortfolioTxRow],
    nav_histories: &HashMap<String, BTreeMap<NaiveDate, f64>>,
    params: &PortfolioHistoryParams,
) -> Result<PortfolioHistoryResponse, String> {
    calculate_portfolio_history_with_mode(transactions, nav_histories, params, "simple_under_1y", "keep_portfolio_mode")
}

pub fn calculate_portfolio_history_with_mode(
    transactions: &[PortfolioTxRow],
    nav_histories: &HashMap<String, BTreeMap<NaiveDate, f64>>,
    params: &PortfolioHistoryParams,
    return_mode_raw: &str,
    zoom_mode_raw: &str,
) -> Result<PortfolioHistoryResponse, String> {
    if transactions.is_empty() { return Err("No portfolio transactions available".into()); }
    let ret_mode = ReturnHorizonMode::parse(return_mode_raw);
    let cfg = PortfolioConfig::load();
    let eps = cfg.active_units_epsilon;
    let rev_win = cfg.reversal_match_window_days.max(1);

    let parse_set = |opt: &Option<String>, upper: bool| -> Option<BTreeSet<String>> {
        opt.as_ref().and_then(|r| {
            let s: BTreeSet<String> = r.split(',').map(|x| if upper { x.trim().to_uppercase() } else { x.trim().to_string() }).filter(|x| !x.is_empty()).collect();
            if s.is_empty() { None } else { Some(s) }
        })
    };
    let (isin_filter, folio_filter) = (parse_set(&params.isin, true), parse_set(&params.folio, false));
    let cat_filter = params.category.as_ref().and_then(|r| {
        let s: BTreeSet<String> = r.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect();
        if s.is_empty() { None } else { Some(s) }
    });

    #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct HKey { folio: String, isin: String }
    struct HMeta { folio: String, isin: String, scheme_code: Option<i64>, fund_name: String, category: String, total_units: f64, last_tx_nav: f64, latest_cas_bal: Option<f64>, has_ob: bool }
    let mut all_holdings: BTreeMap<HKey, HMeta> = BTreeMap::new();
    for tx in transactions {
        if NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").is_err() { continue; }
        let key = HKey { folio: tx.folio_no.trim().to_string(), isin: tx.isin.trim().to_uppercase() };
        let m = all_holdings.entry(key.clone()).or_insert_with(|| HMeta {
            folio: key.folio, isin: key.isin, scheme_code: tx.scheme_code, fund_name: tx.fund_name.trim().to_string(),
            category: if tx.category.trim().is_empty() { "Other".into() } else { tx.category.trim().to_string() }, total_units: 0.0, last_tx_nav: tx.nav, latest_cas_bal: tx.balance_units, has_ob: false,
        });
        if !tx.fund_name.trim().is_empty() { m.fund_name = tx.fund_name.trim().to_string(); }
        if m.scheme_code.is_none() { m.scheme_code = tx.scheme_code; }
        m.total_units += tx.units;
        if tx.nav > 0.0 { m.last_tx_nav = tx.nav; }
        if tx.balance_units.is_some() { m.latest_cas_bal = tx.balance_units; }
        if tx.tx_type == "OPENING_BALANCE" { m.has_ob = true; }
    }
    let (mut available_funds, mut selected_keys, mut has_partial_history) = (Vec::new(), BTreeSet::new(), false);
    for (key, m) in &all_holdings {
        let clean_u = if m.total_units.abs() < eps { 0.0 } else { m.total_units };
        let is_active = clean_u > eps;
        if params.active_only.is_some_and(|req| is_active != req) { continue; }
        if cat_filter.as_ref().is_some_and(|c| !c.contains(&m.category.to_lowercase())) { continue; }
        if folio_filter.as_ref().is_some_and(|f| !f.contains(&m.folio)) { continue; }
        let lnav = nav_histories.get(&m.isin).and_then(|h| h.values().next_back().copied()).unwrap_or(m.last_tx_nav);
        available_funds.push(ChartFundOption {
            folio: m.folio.clone(), isin: m.isin.clone(), scheme_code: m.scheme_code, fund_name: m.fund_name.clone(),
            category: m.category.clone(), is_active, current_units: round4(clean_u), current_value: if is_active && lnav > 0.0 { round2(clean_u * lnav) } else { 0.0 },
        });
        let recon_tol = crate::cas_ingest::config::CasIngestConfig::load().reconciliation_tolerance.max(0.0);
        if isin_filter.as_ref().is_none_or(|i| i.contains(&m.isin)) {
            if m.has_ob || m.latest_cas_bal.is_some_and(|cb| (cb - m.total_units).abs() > recon_tol) { has_partial_history = true; }
            selected_keys.insert(key.clone());
        }
    }
    available_funds.sort_by(|a, b| b.is_active.cmp(&a.is_active).then_with(|| b.current_value.partial_cmp(&a.current_value).unwrap_or(std::cmp::Ordering::Equal)).then_with(|| a.fund_name.cmp(&b.fund_name)));
    if selected_keys.is_empty() { return Err("No funds matched the selected chart filters".into()); }

    #[derive(Default, Clone)]
    struct DayAgg { cashflow: f64, units: f64, tx_nav: Option<f64>, txs: Vec<PortfolioTxRow> }
    let (mut tx_grid, mut tx_dates): (HashMap<HKey, BTreeMap<NaiveDate, DayAgg>>, BTreeSet<NaiveDate>) = (HashMap::new(), BTreeSet::new());
    let (mut min_date, mut max_date): (Option<NaiveDate>, Option<NaiveDate>) = (None, None);

    for tx in transactions {
        let Ok(d) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else { continue };
        let key = HKey { folio: tx.folio_no.trim().to_string(), isin: tx.isin.trim().to_uppercase() };
        if !selected_keys.contains(&key) { continue; }
        min_date = Some(min_date.map_or(d, |m| m.min(d))); max_date = Some(max_date.map_or(d, |m| m.max(d))); tx_dates.insert(d);
        let cf = signed_tx_cashflow(tx, d, transactions, rev_win);
        let agg = tx_grid.entry(key).or_default().entry(d).or_default();
        agg.cashflow += cf; agg.units += tx.units; if tx.nav > 0.0 { agg.tx_nav = Some(tx.nav); }
        agg.txs.push(tx.clone());
    }
    let Some(start_date) = min_date else { return Err("No valid transaction dates found".into()) };
    let today = crate::utils::today_configured_tz();
    let mut end_date = max_date.unwrap_or(today).max(today);
    if let Some(ft) = params.to.as_deref().and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()) { end_date = end_date.min(ft); }
    let eff_from = params.from.as_deref().and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()).or_else(|| match params.period.as_deref()?.trim().to_uppercase().as_str() {
        "1W" => Some(end_date - chrono::Duration::days(7)),
        "1M" => Some(end_date - chrono::Duration::days(30)), "3M" => Some(end_date - chrono::Duration::days(90)),
        "6M" => Some(end_date - chrono::Duration::days(180)), "YTD" => NaiveDate::from_ymd_opt(end_date.year(), 1, 1),
        "1Y" => Some(end_date - chrono::Duration::days(365)), "3Y" => Some(end_date - chrono::Duration::days(365 * 3)),
        "5Y" => Some(end_date - chrono::Duration::days(365 * 5)), "10Y" => Some(end_date - chrono::Duration::days(365 * 10)),
        _ => None,
    });

    let mut nav_dates = BTreeSet::new();
    for k in &selected_keys { if let Some(h) = nav_histories.get(&k.isin) { nav_dates.extend(h.keys().copied().filter(|&d| d >= start_date && d <= end_date)); } }
    let (mut timeline, mut cursor) = (Vec::new(), start_date);
    while cursor <= end_date {
        if !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun) || tx_dates.contains(&cursor) || nav_dates.contains(&cursor) { timeline.push(cursor); }
        cursor += chrono::Duration::days(1);
    }

    let ordered_keys: Vec<HKey> = selected_keys.into_iter().collect();
    let mut states: Vec<(f64, f64, f64, Option<NaiveDate>, std::collections::VecDeque<FifoLot>)> = vec![(0.0, 0.0, 0.0, None, std::collections::VecDeque::new()); ordered_keys.len()];
    let (mut xirr_cfs, mut warm_rate, mut prev_pnl, mut prev_val, mut daily_points) = (Vec::new(), 0.12_f64, None, None, Vec::new());

    for &day in &timeline {
        let (mut day_cf, mut day_cum_cf, mut day_tax_cost, mut day_val, mut act_tot, mut act_nav) = (0.0, 0.0, 0.0, 0.0, 0usize, 0usize);
        for (i, key) in ordered_keys.iter().enumerate() {
            let st = &mut states[i];
            if let Some(agg) = tx_grid.get(key).and_then(|m| m.get(&day)) {
                day_cf += agg.cashflow; st.0 += agg.units; if st.0.abs() < 1e-6 { st.0 = 0.0; }
                st.1 += agg.cashflow; if let Some(n) = agg.tx_nav { st.2 = n; st.3 = Some(day); }
                for t in &agg.txs {
                    if t.units > 0.0 {
                        let g = t.gross_amount.abs();
                        st.4.push_back(FifoLot { purchase_date: day, purchase_nav: g / t.units, units: t.units, cost: g, is_synthetic: t.tx_type == "OPENING_BALANCE", tx_fingerprint: t.tx_fingerprint.clone() });
                    } else if is_reversal_candidate(t, day, &st.4) {
                        let _ = apply_reversal_to_fifo(&mut st.4, t);
                    } else if t.units < 0.0 {
                        let mut rem = t.units.abs();
                        while rem > 1e-9 {
                            let Some(front) = st.4.front_mut() else { break };
                            if front.units <= rem + 1e-9 { rem = (rem - front.units).max(0.0); st.4.pop_front(); }
                            else { let f = rem / front.units; front.units -= rem; front.cost -= front.cost * f; rem = 0.0; }
                        }
                    }
                }
            }
            if let Some(&nv) = nav_histories.get(&key.isin).and_then(|h| h.get(&day)) { st.2 = nv; st.3 = Some(day); }
            if st.0 > eps {
                act_tot += 1;
                day_tax_cost += st.4.iter().map(|l| l.cost).sum::<f64>().max(0.0);
                if st.2 > 0.0 { act_nav += 1; day_val += st.0 * st.2; }
            }
            day_cum_cf += st.1;
        }
        if day_cf.abs() > 1e-6 { xirr_cfs.push(((day - start_date).num_days() as f64, day_cf)); }
        let (inv, pnl) = ((-day_cum_cf).max(0.0), day_val - (-day_cum_cf));
        let d_chg = prev_pnl.map_or(0.0, |p| pnl - p);
        let d_pct = prev_val.filter(|&pv| pv > 1.0).map_or(0.0, |pv| (d_chg / pv) * 100.0);
        prev_pnl = Some(pnl); prev_val = Some(day_val);
        let elapsed_days = (day - start_date).num_days().max(0);
        let (xirr_pct, is_ann, next_warm) = if day_val > 1.0 && elapsed_days >= 1 && !xirr_cfs.is_empty() {
            compute_horizon_return(&cfg, ret_mode, &xirr_cfs, elapsed_days, day_val, warm_rate)
        } else {
            (0.0, ret_mode == ReturnHorizonMode::AlwaysXirr, warm_rate)
        };
        warm_rate = next_warm;
        let status = if act_tot == 0 { "Exited All" } else if act_nav >= act_tot { "All Fund Values Updated" } else { "Partial Fund NAV" };
        if eff_from.is_some_and(|ff| day < ff) { continue; }
        daily_points.push(PortfolioHistoryPoint {
            date: day.format("%Y-%m-%d").to_string(), fy: indian_financial_year(day), quarter: format!("{} Q{}", day.year(), ((day.month() - 1) / 3) + 1),
            daily_cashflow: round2(day_cf), invested_amount: round2((-day_cum_cf).max(0.0)), tax_cost_basis: round2(day_tax_cost),
            current_value: round2(day_val), profit_loss: round2(pnl),
            daily_change: round2(d_chg), daily_change_pct: round2(d_pct), absolute_gain_pct: if inv > 1.0 { round2((pnl / inv) * 100.0) } else { 0.0 },
            xirr: xirr_pct, is_annualized: is_ann, elapsed_days, update_status: status.into(),
        });
    }

    let iv = params.interval.as_deref().map(|s| s.trim().to_lowercase()).unwrap_or_else(|| "daily".into());
    let (applied_interval, series) = match iv.as_str() {
        "weekly" => ("weekly".into(), downsample_series(&daily_points, true)),
        "monthly" => ("monthly".into(), downsample_series(&daily_points, false)),
        _ => ("daily".into(), daily_points),
    };
    if series.is_empty() { return Err("No chart data points available in the requested date range".into()); }
    let (first, last) = (&series[0], series.last().unwrap());
    let nav_cfg = crate::nav_sync::config::NavSyncConfig::load();
    let now_ist = chrono::Utc::now().with_timezone(&chrono_tz::Asia::Kolkata);
    let cutoff_ist = chrono::NaiveTime::from_hms_opt(nav_cfg.night_ist_hour.min(23), nav_cfg.night_ist_minute.min(59), 0).unwrap_or_else(|| chrono::NaiveTime::from_hms_opt(23, 45, 0).unwrap());
    let ist_fresh_target = if now_ist.time() >= cutoff_ist { now_ist.date_naive() } else { now_ist.date_naive() - chrono::Duration::days(1) };
    let expected_date = end_date.min(ist_fresh_target);
    let active_dates: Vec<Option<NaiveDate>> = states.iter().filter(|st| st.0 > eps).map(|st| st.3).collect();
    let nav_active_total = active_dates.len();
    let nav_fresh_count = active_dates.iter().filter(|d| d.is_some_and(|dt| dt >= expected_date)).count();
    let max_fund_date = active_dates.iter().flatten().copied().max();
    let all_same_date = max_fund_date.is_some() && active_dates.iter().all(|d| *d == max_fund_date);
    let (nav_status_state, legacy_status, ref_date_opt) = if nav_active_total == 0 {
        ("exited".to_string(), "Exited All".to_string(), None)
    } else if max_fund_date.is_none() {
        ("no_data".to_string(), "No NAV Data Available".to_string(), None)
    } else if nav_fresh_count == nav_active_total {
        ("up_to_date".to_string(), "All Fund Values Updated".to_string(), max_fund_date)
    } else if nav_fresh_count > 0 {
        ("partial_current".to_string(), "Partial Fund NAV".to_string(), max_fund_date)
    } else if all_same_date {
        ("holiday_uniform".to_string(), "All Fund Values Updated".to_string(), max_fund_date)
    } else {
        ("stale_uneven".to_string(), "Partial Fund NAV".to_string(), max_fund_date)
    };
    let summary = PortfolioHistorySummary {
        start_date: first.date.clone(), end_date: last.date.clone(), total_points: series.len(), starting_value: first.current_value,
        ending_invested: last.invested_amount, ending_tax_cost_basis: last.tax_cost_basis, ending_value: last.current_value, ending_profit_loss: last.profit_loss,
        ending_absolute_gain_pct: last.absolute_gain_pct, ending_xirr: last.xirr,
        ending_is_annualized: last.is_annualized, ending_elapsed_days: last.elapsed_days,
        short_horizon_return_mode: return_mode_raw.to_string(), zoom_return_mode: zoom_mode_raw.to_string(),
        max_daily_gain: round2(series.iter().map(|p| p.daily_change).fold(0.0_f64, f64::max)),
        max_daily_loss: round2(series.iter().map(|p| p.daily_change).fold(0.0_f64, f64::min)),
        is_nav_up_to_date: matches!(nav_status_state.as_str(), "up_to_date" | "holiday_uniform"),
        update_status: legacy_status, nav_status_state, nav_fresh_count, nav_active_total,
        nav_reference_date: ref_date_opt.map(|d| crate::utils::market_date_to_iso(&d.format("%Y-%m-%d").to_string())),
        has_partial_history, has_ambiguous_txs: false, default_hurdle_rate_pct: cfg.default_hurdle_rate_pct,
    };
    Ok(PortfolioHistoryResponse { applied_interval, summary, available_funds, series })
}
fn downsample_series(daily: &[PortfolioHistoryPoint], weekly: bool) -> Vec<PortfolioHistoryPoint> {
    let (mut out, mut cur_bucket): (Vec<PortfolioHistoryPoint>, Option<(i32, u32)>) = (Vec::new(), None);
    for pt in daily {
        let Ok(d) = NaiveDate::parse_from_str(&pt.date, "%Y-%m-%d") else { continue };
        let b = if weekly { let iso = d.iso_week(); (iso.year(), iso.week()) } else { (d.year(), d.month()) };
        if cur_bucket == Some(b) {
            if let Some(last) = out.last_mut() {
                let (pcf, pchg) = (last.daily_cashflow, last.daily_change);
                *last = pt.clone();
                last.daily_cashflow = round2(pcf + pt.daily_cashflow);
                last.daily_change = round2(pchg + pt.daily_change);
            }
        } else { cur_bucket = Some(b); out.push(pt.clone()); }
    }
    out
}

pub use super::xirr_solver::solve_warm_xirr;
