use super::{fifo::*, nav_lookup::NavSnapshot};
use crate::portfolio::{config::PortfolioConfig, models::analytics::{CapitalGainLot, CapitalGainsResponse, CapitalGainsSummary, Category, GainTerm, TaxHarvestCandidate, TaxHarvestingSummary}};
use crate::utils::{round2, round4};
use chrono::{Datelike, NaiveDate};
use std::collections::{BTreeSet, HashMap, VecDeque};

pub fn indian_financial_year(date: NaiveDate) -> String {
    let y = date.year();
    if date.month() >= 4 { format!("{}-{:02}", y, (y + 1) % 100) } else { format!("{}-{:02}", y - 1, y % 100) }
}

fn add_calendar_months(date: NaiveDate, months: u32) -> NaiveDate {
    let total = (date.year() as u32) * 12 + (date.month() - 1) + months;
    let (ty, tm) = ((total / 12) as i32, (total % 12) + 1);
    let max_d = match tm {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31, 4 | 6 | 9 | 11 => 30,
        2 => if (ty % 4 == 0 && ty % 100 != 0) || (ty % 400 == 0) { 29 } else { 28 },
        _ => 28,
    };
    NaiveDate::from_ymd_opt(ty, tm, date.day().min(max_d)).unwrap_or(date)
}

fn classify_indian_capital_gain(cfg: &PortfolioConfig, category: &Category, purchase_date: NaiveDate, sale_date: NaiveDate) -> (GainTerm, &'static str) {
    let apr_2023 = NaiveDate::parse_from_str(&cfg.debt_cutoff_date, "%Y-%m-%d").unwrap_or_else(|_| NaiveDate::from_ymd_opt(2023, 4, 1).unwrap());
    let jul_2024 = NaiveDate::parse_from_str(&cfg.ltcg_reform_date, "%Y-%m-%d").unwrap_or_else(|_| NaiveDate::from_ymd_opt(2024, 7, 23).unwrap());
    match category {
        Category::Equity => if sale_date > add_calendar_months(purchase_date, cfg.equity_ltcg_months) { (GainTerm::LTCG, "Equity > LTCG months (Sec 112A)") } else { (GainTerm::STCG, "Equity <= LTCG months (Sec 111A)") },
        Category::Debt => if purchase_date >= apr_2023 { (GainTerm::STCG, "Debt acquired >= cutoff (Sec 50AA)") } else {
            let req = if sale_date >= jul_2024 { cfg.post_reform_ltcg_months } else { cfg.legacy_ltcg_months };
            if sale_date > add_calendar_months(purchase_date, req) { (GainTerm::LTCG, "Debt acquired < cutoff (> LTCG months)") } else { (GainTerm::STCG, "Debt acquired < cutoff (<= LTCG months)") }
        },
        Category::Hybrid | Category::Other => {
            let req = if sale_date >= jul_2024 { cfg.post_reform_ltcg_months } else { cfg.legacy_ltcg_months };
            if sale_date > add_calendar_months(purchase_date, req) { (GainTerm::LTCG, "Hybrid/Other > LTCG months") } else { (GainTerm::STCG, "Hybrid/Other <= LTCG months") }
        }
    }
}
struct ActiveQueueMeta {
    folio: String, isin: String, scheme_code: Option<i64>, fund_name: String,
    category: Category, last_tx_nav: f64, latest_cas_bal: Option<f64>, lots: VecDeque<FifoLot>,
}

pub fn calculate_capital_gains(
    transactions: &[PortfolioTxRow],
    nav_by_code: &HashMap<i64, NavSnapshot>,
    nav_by_isin: &HashMap<String, NavSnapshot>,
    fy_filter: Option<&str>,
    custom_exemption_limit: Option<f64>,
) -> CapitalGainsResponse {
    let cfg = PortfolioConfig::load();
    let normalized_fy = fy_filter.map(|s| s.trim().trim_start_matches("FY").trim_start_matches("fy").trim().to_string()).filter(|s| !s.is_empty());
    let annual_limit = custom_exemption_limit.filter(|v| *v > 0.0).unwrap_or(cfg.default_sec_112a_limit);

    let mut queues: HashMap<(String, String), ActiveQueueMeta> = HashMap::new();
    let mut all_lots: Vec<CapitalGainLot> = Vec::new();
    let mut fy_set: BTreeSet<String> = BTreeSet::new();

    for tx in transactions {
        let Ok(tx_date) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else { continue };
        let isin_clean = tx.isin.trim().to_uppercase();
        let category = parse_category(&tx.category);
        let entry = queues.entry((tx.folio_no.clone(), isin_clean.clone())).or_insert_with(|| ActiveQueueMeta {
            folio: tx.folio_no.clone(), isin: isin_clean.clone(), scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.clone(), category: category.clone(), last_tx_nav: tx.nav, latest_cas_bal: tx.balance_units, lots: VecDeque::new(),
        });
        if entry.scheme_code.is_none() { entry.scheme_code = tx.scheme_code; }
        if !tx.fund_name.is_empty() { entry.fund_name = tx.fund_name.clone(); }
        if tx.nav > 0.0 { entry.last_tx_nav = tx.nav; }
        if tx.balance_units.is_some() { entry.latest_cas_bal = tx.balance_units; }
        if tx.units > 0.0 {
            let gross = tx.gross_amount.abs();
            entry.lots.push_back(FifoLot { purchase_date: tx_date, purchase_nav: gross / tx.units, units: tx.units, cost: gross, is_synthetic: tx.tx_type == "OPENING_BALANCE", tx_fingerprint: tx.tx_fingerprint.clone() });
        } else if is_reversal_candidate(tx, tx_date, &entry.lots) {
            apply_reversal_to_fifo(&mut entry.lots, tx);
        } else if tx.units < 0.0 {
            let (tot_sold, tot_net, tot_stt) = (tx.units.abs(), tx.net_amount.abs(), tx.stt.abs());
            let sale_fy = indian_financial_year(tx_date);
            fy_set.insert(sale_fy.clone());
            let mut rem = tot_sold;
            while rem > 1e-9 {
                let Some(front) = entry.lots.front_mut() else { break };
                let (mu, mc, pd, pnav) = if front.units <= rem + 1e-9 {
                    let v = (front.units, front.cost, front.purchase_date, front.purchase_nav);
                    rem = (rem - front.units).max(0.0); entry.lots.pop_front(); v
                } else {
                    let f = rem / front.units; let c = front.cost * f;
                    let v = (rem, c, front.purchase_date, front.purchase_nav);
                    front.units -= rem; front.cost -= c; rem = 0.0; v
                };
                let share = if tot_sold > 0.0 { mu / tot_sold } else { 0.0 };
                let (proc, stt) = (tot_net * share, tot_stt * share);
                let (term, note) = classify_indian_capital_gain(&cfg, &category, pd, tx_date);
                all_lots.push(CapitalGainLot {
                    financial_year: sale_fy.clone(), folio: tx.folio_no.clone(), isin: isin_clean.clone(),
                    fund_name: tx.fund_name.clone(), category: category.clone(), purchase_date: pd.format("%Y-%m-%d").to_string(),
                    sale_date: tx_date.format("%Y-%m-%d").to_string(), holding_days: (tx_date - pd).num_days(),
                    gain_term: term, tax_rule_note: note.into(), units_sold: round4(mu), purchase_nav: round4(pnav),
                    sale_nav: round4(tx.nav), cost_of_acquisition: round2(mc), net_sale_consideration: round2(proc),
                    stt_paid: round2(stt), capital_gain: round2(proc - mc),
                });
            }
        }
    }
    let today = crate::utils::today_configured_tz();
    let current_fy = indian_financial_year(today);
    fy_set.insert(current_fy.clone());
    let realised_eq_ltcg: f64 = all_lots.iter().filter(|l| l.financial_year == current_fy && matches!(l.category, Category::Equity) && l.gain_term == GainTerm::LTCG).map(|l| l.capital_gain).sum();
    let remaining_headroom = (annual_limit - realised_eq_ltcg).max(0.0);

    let mut eligible = Vec::new();
    let mut tot_elig_ltcg = 0.0;
    let mut skipped_incomplete_funds: Vec<String> = Vec::new();
    let recon_tol = crate::cas_ingest::config::CasIngestConfig::load().reconciliation_tolerance.max(0.0);
    for (_, q) in queues {
        let tot_u: f64 = q.lots.iter().map(|l| l.units).sum();
        if !matches!(q.category, Category::Equity) || tot_u <= cfg.active_units_epsilon { continue; }
        let has_missing_txs = q.lots.iter().any(|l| l.is_synthetic)
            || q.latest_cas_bal.is_some_and(|cb| (cb - tot_u).abs() > recon_tol);
        if has_missing_txs {
            skipped_incomplete_funds.push(q.fund_name.clone());
            continue;
        }
        let latest_nav = q.scheme_code.and_then(|c| nav_by_code.get(&c).map(|s| s.latest_nav)).or_else(|| nav_by_isin.get(&q.isin).map(|s| s.latest_nav)).unwrap_or(q.last_tx_nav);
        if latest_nav <= 0.0 { continue; }
        for lot in &q.lots {
            let cutoff = add_calendar_months(lot.purchase_date, cfg.equity_ltcg_months);
            if today <= cutoff { break; }
            let cpu = if lot.units > 0.0 { lot.cost / lot.units } else { lot.purchase_nav };
            let gpu = latest_nav - cpu;
            let lg = lot.units * gpu;
            if gpu > 0.0001 && lg > 1.0 {
                tot_elig_ltcg += lg;
                eligible.push((q.folio.clone(), q.isin.clone(), q.fund_name.clone(), lot.purchase_date, cutoff + chrono::Duration::days(1), lot.units, lot.purchase_nav, latest_nav, cpu, gpu, lg));
            }
        }
    }
    eligible.sort_by(|a, b| a.3.cmp(&b.3).then_with(|| a.0.cmp(&b.0)));

    let (mut headroom_left, mut candidates, mut rec_gain, mut rec_redeem) = (remaining_headroom, Vec::new(), 0.0, 0.0);
    for (folio, isin, fund_name, pd, elig_since, units, pnav, lnav, cpu, gpu, lg) in eligible {
        if headroom_left <= 1.0 { break; }
        let (ru, partial) = if lg <= headroom_left { (units, false) } else { ((headroom_left / gpu).min(units), true) };
        if ru <= 0.0001 { continue; }
        let (cb, rv, gh) = (ru * cpu, ru * lnav, ru * gpu);
        headroom_left = (headroom_left - gh).max(0.0); rec_gain += gh; rec_redeem += rv;
        candidates.push(TaxHarvestCandidate {
            folio, isin, fund_name, purchase_date: pd.format("%Y-%m-%d").to_string(), ltcg_eligible_since: elig_since.format("%Y-%m-%d").to_string(),
            holding_days: (today - pd).num_days(), total_lot_units: round4(units), suggested_redeem_units: round4(ru), is_partial_lot: partial,
            purchase_nav: round4(pnav), latest_nav: round4(lnav), cost_basis_of_suggested: round2(cb), redemption_value_of_suggested: round2(rv), estimated_ltcg_harvested: round2(gh),
        });
    }
    let notes = vec![
        format!("Statutory Section 112A Equity LTCG exemption limit is ₹1,25,000/FY (configured limit: ₹{annual_limit:.2})."),
        "FIFO Safeguard: Only tranches held > 12 months at the front of each folio's FIFO queue are suggested; scanning stops before any <= 12-month STCG lot.".into(),
        "Reinvestment Note: In Indian mutual funds, you can immediately reinvest harvested proceeds on the same/next day (there is no wash-sale disallowance rule on LTCG harvesting in India).".into(),
    ];
    let has_partial_history = !skipped_incomplete_funds.is_empty();
    let partial_history_note = has_partial_history.then(|| {
        "Tax-harvesting suggestions are unavailable due to incomplete transaction history. Upload a CAS covering your full investment period to unlock your harvest plan.".into()
    });
    let tax_harvesting = TaxHarvestingSummary {
        current_fy, annual_ltcg_exemption_limit: round2(annual_limit), already_realised_equity_ltcg_this_fy: round2(realised_eq_ltcg),
        remaining_exemption_headroom: round2(remaining_headroom), total_eligible_unrealised_ltcg: round2(tot_elig_ltcg),
        recommended_harvest_gain: round2(rec_gain), recommended_redemption_amount: round2(rec_redeem),
        unused_headroom_after_harvest: round2(headroom_left), candidates, notes,
        has_partial_history, partial_history_note,
    };

    let lots: Vec<CapitalGainLot> = match &normalized_fy {
        Some(tfy) => all_lots.into_iter().filter(|l| l.financial_year == *tfy).collect(),
        None => all_lots,
    };
    let mut s = CapitalGainsSummary::default();
    for l in &lots {
        s.total_stt_paid += l.stt_paid;
        match (&l.category, l.gain_term) {
            (Category::Equity, GainTerm::STCG) => s.equity_stcg += l.capital_gain, (Category::Equity, GainTerm::LTCG) => s.equity_ltcg += l.capital_gain,
            (Category::Debt, GainTerm::STCG) => s.debt_stcg += l.capital_gain, (Category::Debt, GainTerm::LTCG) => s.debt_ltcg += l.capital_gain,
            (_, GainTerm::STCG) => s.other_stcg += l.capital_gain, (_, GainTerm::LTCG) => s.other_ltcg += l.capital_gain,
        }
    }
    s.equity_stcg = round2(s.equity_stcg); s.equity_ltcg = round2(s.equity_ltcg);
    s.debt_stcg = round2(s.debt_stcg); s.debt_ltcg = round2(s.debt_ltcg);
    s.other_stcg = round2(s.other_stcg); s.other_ltcg = round2(s.other_ltcg);
    s.total_stcg = round2(s.equity_stcg + s.debt_stcg + s.other_stcg);
    s.total_ltcg = round2(s.equity_ltcg + s.debt_ltcg + s.other_ltcg);
    s.total_capital_gain = round2(s.total_stcg + s.total_ltcg);
    s.total_stt_paid = round2(s.total_stt_paid);

    CapitalGainsResponse { financial_year_filter: normalized_fy, available_financial_years: fy_set.into_iter().rev().collect(), summary: s, lots, tax_harvesting, has_ambiguous_txs: false, reinvest_switch_days: cfg.reinvest_switch_days.max(0), reinvest_purchase_days: cfg.reinvest_purchase_days.max(0) }
}
