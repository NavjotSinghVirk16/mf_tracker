use super::{fifo::*, nav_lookup::NavSnapshot, xirr_solver::{ReturnHorizonMode, compute_horizon_return}};
use crate::portfolio::{config::PortfolioConfig, models::analytics::{Category, DashboardResponse, FundSummary}};
use crate::utils::{round2, round4};
use chrono::NaiveDate;
use std::collections::{HashMap, VecDeque};

pub fn calculate_dashboard(
    transactions: &[PortfolioTxRow],
    nav_by_code: &HashMap<i64, NavSnapshot>,
    nav_by_isin: &HashMap<String, NavSnapshot>,
) -> DashboardResponse {
    calculate_dashboard_with_mode(transactions, nav_by_code, nav_by_isin, "simple_under_1y", "keep_portfolio_mode")
}

pub fn calculate_dashboard_with_mode(
    transactions: &[PortfolioTxRow],
    nav_by_code: &HashMap<i64, NavSnapshot>,
    nav_by_isin: &HashMap<String, NavSnapshot>,
    return_mode_raw: &str,
    zoom_mode_raw: &str,
) -> DashboardResponse {
    let ret_mode = ReturnHorizonMode::parse(return_mode_raw);
    if transactions.is_empty() {
        return DashboardResponse {
            funds: Vec::new(), exited_funds: Vec::new(), overall_out_of_pocket_invested: 0.0,
            overall_invested: 0.0, overall_current_value: 0.0, overall_unrealised_gain: 0.0,
            overall_realised_gain: 0.0, overall_gain: 0.0, overall_xirr: 0.0,
            overall_is_annualized: ret_mode == ReturnHorizonMode::AlwaysXirr,
            overall_holding_days: 0, short_horizon_return_mode: return_mode_raw.to_string(),
            zoom_return_mode: zoom_mode_raw.to_string(), overall_todays_gain: 0.0,
            has_partial_history: false, has_ambiguous_txs: false,
        };
    }

    struct HoldingAcc {
        folio: String, amc_name: String, isin: String, scheme_code: Option<i64>, fund_name: String,
        category: Category, fifo_lots: VecDeque<FifoLot>, total_cost_sold: f64,
        realised_gain: f64, last_tx_nav: f64, last_tx_date: String, latest_cas_bal: Option<f64>,
        has_opening_baseline: bool, cashflows: Vec<(NaiveDate, f64)>,
    }

    let mut holdings_map: HashMap<(String, String), HoldingAcc> = HashMap::new();
    let mut overall_cashflows: Vec<(NaiveDate, f64)> = Vec::new();
    let mut latest_valuation_date: Option<NaiveDate> = None;
    let today = crate::utils::today_configured_tz();
    for tx in transactions {
        let parsed_date = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").ok();
        let fallback_date = parsed_date.unwrap_or(today);
        let key = (tx.folio_no.clone(), tx.isin.trim().to_uppercase());
        let entry = holdings_map.entry(key).or_insert_with(|| HoldingAcc {
            folio: tx.folio_no.clone(), amc_name: tx.amc_name.clone(), isin: tx.isin.trim().to_uppercase(), scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.clone(), category: parse_category(&tx.category),
            fifo_lots: VecDeque::new(), total_cost_sold: 0.0, realised_gain: 0.0,
            last_tx_nav: tx.nav, last_tx_date: tx.tx_date.trim().to_string(), latest_cas_bal: tx.balance_units,
            has_opening_baseline: tx.tx_type == "OPENING_BALANCE", cashflows: Vec::new(),
        });
        if entry.amc_name.trim().is_empty() && !tx.amc_name.trim().is_empty() { entry.amc_name = tx.amc_name.clone(); }
        if entry.scheme_code.is_none() && tx.scheme_code.is_some() { entry.scheme_code = tx.scheme_code; }
        if !tx.fund_name.is_empty() { entry.fund_name = tx.fund_name.clone(); }
        if tx.nav > 0.0 { entry.last_tx_nav = tx.nav; entry.last_tx_date = tx.tx_date.trim().to_string(); }
        if tx.balance_units.is_some() { entry.latest_cas_bal = tx.balance_units; }
        if tx.tx_type == "OPENING_BALANCE" { entry.has_opening_baseline = true; }

        let signed_cf = if tx.units > 0.0 {
            let gross = tx.gross_amount.abs();
            entry.fifo_lots.push_back(FifoLot { purchase_date: fallback_date, purchase_nav: gross / tx.units, units: tx.units, cost: gross, is_synthetic: tx.tx_type == "OPENING_BALANCE", tx_fingerprint: tx.tx_fingerprint.clone() });
            -gross
        } else if is_reversal_candidate(tx, fallback_date, &entry.fifo_lots) {
            let (_, cc, md) = apply_reversal_to_fifo(&mut entry.fifo_lots, tx);
            if let Some(d) = md {
                if let Some(p) = entry.cashflows.iter().rposition(|x| x.0 == d && (x.1 + cc).abs() <= 1.0) { entry.cashflows.remove(p); }
                if let Some(p) = overall_cashflows.iter().rposition(|x| x.0 == d && (x.1 + cc).abs() <= 1.0) { overall_cashflows.remove(p); }
            }
            0.0
        } else if tx.units < 0.0 {
            let (mut rem, mut cost_sold) = (tx.units.abs(), 0.0);
            while rem > 1e-9 {
                let Some(front) = entry.fifo_lots.front_mut() else { break };
                if front.units <= rem + 1e-9 { cost_sold += front.cost; rem = (rem - front.units).max(0.0); entry.fifo_lots.pop_front(); }
                else { let f = rem / front.units; cost_sold += front.cost * f; front.units -= rem; front.cost -= front.cost * f; rem = 0.0; }
            }
            let net = tx.net_amount.abs();
            entry.total_cost_sold += cost_sold;
            entry.realised_gain += net - cost_sold;
            net
        } else if tx.tx_type.eq_ignore_ascii_case("DIVIDEND") {
            let div = tx.net_amount.abs(); entry.realised_gain += div; div
        } else { -tx.gross_amount.abs() };

        if let Some(d) = parsed_date {
            if signed_cf.abs() > f64::EPSILON {
                entry.cashflows.push((d, signed_cf));
                overall_cashflows.push((d, signed_cf));
            }
            if latest_valuation_date.map_or(true, |ld| d > ld) { latest_valuation_date = Some(d); }
        }
    }

    let cfg = PortfolioConfig::load();
    let eps = cfg.active_units_epsilon;
    let recon_tol = crate::cas_ingest::config::CasIngestConfig::load().reconciliation_tolerance.max(0.0);
    let val_date = latest_valuation_date.map_or(today, |d| d.max(today));
    let (mut active_funds, mut exited_funds) = (Vec::new(), Vec::new());
    let (mut tot_val, mut tot_inv, mut tot_unr, mut tot_real, mut tot_1d) = (0.0, 0.0, 0.0, 0.0, 0.0);

    let mut any_partial = false;
    for (_, acc) in holdings_map {
        let raw_units: f64 = acc.fifo_lots.iter().map(|l| l.units).sum();
        let rem_cost: f64 = acc.fifo_lots.iter().map(|l| l.cost).sum();
        let unrec_gap = acc.latest_cas_bal.is_some_and(|cb| (cb - raw_units).abs() > recon_tol);
        let partial_note = if unrec_gap {
            Some("Missing intermediate CAS transactions. Import missing statements for exact cost, P&L & XIRR.".into())
        } else if acc.has_opening_baseline {
            Some("Partial CAS history: Value & Cost are exact; XIRR & earlier gains need prior statements.".into())
        } else { None };
        let has_partial = partial_note.is_some();
        if has_partial { any_partial = true; }
        tot_real += acc.realised_gain;
        if raw_units > eps {
            let fallback_dt = (!acc.last_tx_date.is_empty()).then(|| acc.last_tx_date.clone());
            let snap = acc.scheme_code.and_then(|c| nav_by_code.get(&c).cloned())
                .or_else(|| nav_by_isin.get(&acc.isin).cloned())
                .unwrap_or(NavSnapshot { latest_nav: acc.last_tx_nav, prev_nav: acc.last_tx_nav, latest_nav_date: fallback_dt.clone() });
            let nav_date = snap.latest_nav_date.or(fallback_dt).map(|d| crate::utils::market_date_to_iso(&d));
            let cur = raw_units * snap.latest_nav;
            let inv = rem_cost.max(0.0);
            let unr = cur - inv;
            let abs_g = unr + acc.realised_gain;
            let d1 = raw_units * (snap.latest_nav - snap.prev_nav);
            let first_d = acc.cashflows.first().map(|x| x.0).unwrap_or(val_date);
            let hold_days = (val_date - first_d).num_days().max(0);
            let rel_cfs: Vec<(f64, f64)> = acc.cashflows.iter().map(|&(d, amt)| ((d - first_d).num_days() as f64, amt)).collect();
            let (xirr, is_ann, _) = if cur > 0.0 && !rel_cfs.is_empty() { compute_horizon_return(&cfg, ret_mode, &rel_cfs, hold_days, cur, 0.12) } else { (0.0, ret_mode == ReturnHorizonMode::AlwaysXirr, 0.12) };
            let f_oop = (-acc.cashflows.iter().map(|x| x.1).sum::<f64>()).max(0.0);
            tot_val += cur; tot_inv += inv; tot_unr += unr; tot_1d += d1;
            active_funds.push(FundSummary {
                isin: acc.isin, amc_name: acc.amc_name, fund_name: acc.fund_name, category: acc.category, folio: acc.folio, is_active: true,
                active_units: round4(raw_units), out_of_pocket_invested: round2(f_oop), amount_invested: round2(inv), current_value: round2(cur),
                unrealised_gain: round2(unr), unrealised_gain_pct: if inv > 0.0 { round2((unr / inv) * 100.0) } else { 0.0 },
                realised_gain: round2(acc.realised_gain), absolute_gain: round2(abs_g),
                absolute_gain_pct: if inv > 0.0 { round2((abs_g / inv) * 100.0) } else { 0.0 },
                xirr, is_annualized: is_ann, holding_days: hold_days, todays_gain: round2(d1), todays_change_pct_of_total: 0.0,
                latest_nav_date: nav_date, has_partial_history: has_partial, partial_history_note: partial_note,
            });
        } else {
            let first_d = acc.cashflows.first().map(|x| x.0).unwrap_or(val_date);
            let exit_d = acc.cashflows.last().map(|x| x.0).unwrap_or(first_d);
            let hold_days = (exit_d - first_d).num_days().max(0);
            let rel_cfs: Vec<(f64, f64)> = acc.cashflows.iter().map(|&(d, amt)| ((d - first_d).num_days() as f64, amt)).collect();
            let (xirr, is_ann, _) = if !rel_cfs.is_empty() { compute_horizon_return(&cfg, ret_mode, &rel_cfs, hold_days, 0.0, 0.12) } else { (0.0, ret_mode == ReturnHorizonMode::AlwaysXirr, 0.12) };
            let pct = if acc.total_cost_sold > 0.0 { (acc.realised_gain / acc.total_cost_sold) * 100.0 } else { 0.0 };
            exited_funds.push(FundSummary {
                isin: acc.isin, amc_name: acc.amc_name, fund_name: acc.fund_name, category: acc.category, folio: acc.folio, is_active: false,
                active_units: 0.0, out_of_pocket_invested: 0.0, amount_invested: 0.0, current_value: 0.0, unrealised_gain: 0.0, unrealised_gain_pct: 0.0,
                realised_gain: round2(acc.realised_gain), absolute_gain: round2(acc.realised_gain),
                absolute_gain_pct: round2(pct), xirr, is_annualized: is_ann, holding_days: hold_days, todays_gain: 0.0, todays_change_pct_of_total: 0.0,
                latest_nav_date: None, has_partial_history: has_partial, partial_history_note: partial_note,
            });
        }
    }

    active_funds.sort_by(|a, b| b.current_value.partial_cmp(&a.current_value).unwrap_or(std::cmp::Ordering::Equal));
    exited_funds.sort_by(|a, b| b.realised_gain.partial_cmp(&a.realised_gain).unwrap_or(std::cmp::Ordering::Equal));
    if tot_val > 0.0 {
        for f in &mut active_funds { f.todays_change_pct_of_total = round2((f.todays_gain / tot_val) * 100.0); }
    }
    let ov_first = overall_cashflows.first().map(|x| x.0).unwrap_or(val_date);
    let ov_days = (val_date - ov_first).num_days().max(0);
    let ov_cfs: Vec<(f64, f64)> = overall_cashflows.iter().map(|&(d, amt)| ((d - ov_first).num_days() as f64, amt)).collect();
    let (overall_xirr, overall_is_ann, _) = if tot_val > 0.0 && !ov_cfs.is_empty() {
        compute_horizon_return(&cfg, ret_mode, &ov_cfs, ov_days, tot_val, 0.12)
    } else { (0.0, ret_mode == ReturnHorizonMode::AlwaysXirr, 0.12) };

    let tot_oop = (-overall_cashflows.iter().map(|x| x.1).sum::<f64>()).max(0.0);
    DashboardResponse {
        funds: active_funds, exited_funds, overall_out_of_pocket_invested: round2(tot_oop),
        overall_invested: round2(tot_inv), overall_current_value: round2(tot_val),
        overall_unrealised_gain: round2(tot_unr), overall_realised_gain: round2(tot_real),
        overall_gain: round2(tot_unr + tot_real), overall_xirr, overall_is_annualized: overall_is_ann,
        overall_holding_days: ov_days, short_horizon_return_mode: return_mode_raw.to_string(),
        zoom_return_mode: zoom_mode_raw.to_string(), overall_todays_gain: round2(tot_1d),
        has_partial_history: any_partial, has_ambiguous_txs: false,
    }
}
