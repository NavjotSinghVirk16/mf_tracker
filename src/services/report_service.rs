use std::collections::{BTreeSet, HashMap, VecDeque};

use chrono::{Datelike, NaiveDate};
use rusqlite::Connection;
use tracing::{debug, debug_span, trace, warn};
use xirr::{Payment, compute};

use crate::models::analytics::{
    CapitalGainLot, CapitalGainsResponse, CapitalGainsSummary, Category, DashboardResponse,
    FundSummary, GainTerm, TaxHarvestCandidate, TaxHarvestingSummary,
};

/// Statutory Section 112A Equity LTCG annual exemption limit (₹1,25,000 from FY 2024-25 onward).
/// Callers can override this via `?limit=...` on `/api/capital-gains` if desired.
pub const DEFAULT_SEC_112A_EXEMPTION_LIMIT: f64 = 125_000.0;

/// Enriched transaction row loaded from `transactions JOIN folios` in the user's portfolio DB.
#[derive(Debug, Clone)]
pub struct PortfolioTxRow {
    pub folio_no: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub tx_date: String, // YYYY-MM-DD
    pub tx_type: String,
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
}

fn has_reversal_keyword(tx: &PortfolioTxRow) -> bool {
    let t = tx.tx_type.trim().to_ascii_lowercase();
    let d = tx.description.trim().to_ascii_lowercase();
    t == "reversal"
        || d.contains("reversal")
        || d.contains("reversed")
        || d.contains("bounced")
        || d.contains("dishonour")
        || d.contains("rejected")
        || d.contains("credit not received")
        || d.contains("payment not received")
        || d.contains("not realised")
        || d.contains("not realized")
        || d.contains("insufficient fund")
        || d.contains("ecs return")
        || d.contains("nach return")
}

/// Determines whether a negative-unit transaction is a failed/reversed purchase:
/// 1. Explicit reversal/bounce/credit-not-received wording in `tx_type` or `description`, OR
/// 2. Structural CAS match: exact unit count (`<= 1e-4` diff) AND exact gross amount (`<= ₹1.00` diff)
///    matching an existing purchase lot in `fifo_lots` within 15 calendar days of purchase.
fn is_reversal_candidate(
    tx: &PortfolioTxRow,
    tx_date: NaiveDate,
    fifo_lots: &VecDeque<FifoLot>,
) -> bool {
    if tx.units >= -1e-9 {
        return false;
    }
    if has_reversal_keyword(tx) {
        return true;
    }

    let neg_units = tx.units.abs();
    let neg_gross = tx.gross_amount.abs();

    fifo_lots.iter().rev().any(|lot| {
        let days_apart = (tx_date - lot.purchase_date).num_days().abs();
        let units_match = (lot.units - neg_units).abs() <= 1e-4;
        let amount_match = (lot.cost - neg_gross).abs() <= 1.00;
        days_apart <= 15 && units_match && amount_match
    })
}

/// Cancels a reversed purchase tranche from `fifo_lots` without booking capital gains/losses.
/// Prioritizes exact `(units, cost, date)` match first, then exact unit count, then FIFO fallback.
fn apply_reversal_to_fifo(
    fifo_lots: &mut VecDeque<FifoLot>,
    tx: &PortfolioTxRow,
) -> (f64, f64, Option<NaiveDate>) {
    let mut units_to_cancel = tx.units.abs();
    if units_to_cancel <= 1e-9 {
        return (0.0, 0.0, None);
    }

    let target_cost = tx.gross_amount.abs();
    let tx_date_opt = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").ok();

    // 1a. Best match: exact units (<= 1e-4) AND exact cost (<= ₹1.00), within 30 days of tx_date
    if let Some(idx) = fifo_lots.iter().rposition(|l| {
        (l.units - units_to_cancel).abs() <= 1e-4
            && (l.cost - target_cost).abs() <= 1.00
            && tx_date_opt.map_or(true, |td| (td - l.purchase_date).num_days().abs() <= 30)
    }) {
        let removed = fifo_lots.remove(idx).unwrap();
        trace!(
            folio = %tx.folio_no,
            isin = %tx.isin,
            tx_date = %tx.tx_date,
            matched_purchase_date = %removed.purchase_date,
            units = removed.units,
            cost = removed.cost,
            "Cancelled exact FIFO lot (units + cost match) for reversal"
        );
        return (removed.units, removed.cost, Some(removed.purchase_date));
    }

    // 1b. Second match: exact units (<= 1e-4) anywhere in active lots
    if let Some(idx) = fifo_lots
        .iter()
        .rposition(|l| (l.units - units_to_cancel).abs() <= 1e-4)
    {
        let removed = fifo_lots.remove(idx).unwrap();
        trace!(
            folio = %tx.folio_no,
            isin = %tx.isin,
            tx_date = %tx.tx_date,
            matched_purchase_date = %removed.purchase_date,
            units = removed.units,
            cost = removed.cost,
            "Cancelled exact FIFO lot (units match) for reversal"
        );
        return (removed.units, removed.cost, Some(removed.purchase_date));
    }

    let mut cancelled_units = 0.0;
    let mut cancelled_cost = 0.0;
    let mut matched_date = None;
    while units_to_cancel > 1e-9 {
        let Some(front) = fifo_lots.front_mut() else {
            break;
        };
        if matched_date.is_none() {
            matched_date = Some(front.purchase_date);
        }
        if front.units <= units_to_cancel + 1e-9 {
            cancelled_units += front.units;
            cancelled_cost += front.cost;
            units_to_cancel = (units_to_cancel - front.units).max(0.0);
            fifo_lots.pop_front();
        } else {
            let frac = units_to_cancel / front.units;
            let cost_part = front.cost * frac;
            cancelled_units += units_to_cancel;
            cancelled_cost += cost_part;
            front.units -= units_to_cancel;
            front.cost -= cost_part;
            units_to_cancel = 0.0;
        }
    }
    warn!(
        folio = %tx.folio_no,
        isin = %tx.isin,
        tx_date = %tx.tx_date,
        cancelled_units,
        cancelled_cost,
        "Applied fallback FIFO reversal cancellation"
    );
    (cancelled_units, cancelled_cost, matched_date)
}

/// Latest and previous trading-day NAVs resolved from `amfi_nav.db`.
#[derive(Debug, Clone, Copy)]
pub struct NavSnapshot {
    pub latest_nav: f64,
    pub prev_nav: f64,
}

/// Single purchase tranche tracked in a per-folio FIFO queue.
#[derive(Debug, Clone)]
struct FifoLot {
    purchase_date: NaiveDate,
    purchase_nav: f64,
    units: f64,
    cost: f64, // Gross cash outflow for this lot (includes stamp duty)
}

/// Loads all transactions ordered chronologically from the user's unlocked `portfolio.db`.
pub fn load_all_portfolio_transactions(conn: &Connection) -> Result<Vec<PortfolioTxRow>, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT
                f.folio_no,
                t.isin,
                t.scheme_code,
                t.fund_name,
                t.category,
                t.tx_date,
                t.tx_type,
                t.description,
                t.units,
                t.nav,
                t.gross_amount,
                t.stamp_duty,
                t.stt,
                t.net_amount
                FROM transactions t
                JOIN folios f ON f.id = t.folio_id
                ORDER BY
                t.tx_date ASC,
                CASE
                    WHEN t.units > 0 THEN 0
                    WHEN t.units = 0 THEN 1
                    ELSE 2
                END ASC,
                t.id ASC
            ",
        )
        .map_err(|e| format!("Failed preparing portfolio query: {}", e))?;

    let rows = stmt
        .query_map([], |r| {
            Ok(PortfolioTxRow {
                folio_no: r.get(0)?,
                isin: r.get(1)?,
                scheme_code: r.get(2)?,
                fund_name: r.get(3)?,
                category: r.get(4)?,
                tx_date: r.get(5)?,
                tx_type: r.get(6)?,
                description: r.get(7)?,
                units: r.get(8)?,
                nav: r.get(9)?,
                gross_amount: r.get(10)?,
                stamp_duty: r.get(11)?,
                stt: r.get(12)?,
                net_amount: r.get(13)?,
            })
        })
        .map_err(|e| format!("Failed querying portfolio transactions: {}", e))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("Row read error: {}", e))?);
    }
    trace!(tx_count = out.len(), "Loaded chronological portfolio transactions");
    Ok(out)
}

/// Fetches the latest two NAV data points per scheme from `amfi_nav.db` so we can compute
/// both current value and 1-day (`todays_gain`) change.
pub fn fetch_nav_snapshots(
    nav_conn: &Connection,
    txs: &[PortfolioTxRow],
) -> Result<(HashMap<i64, NavSnapshot>, HashMap<String, NavSnapshot>), String> {
    let mut by_code: HashMap<i64, NavSnapshot> = HashMap::new();
    let mut by_isin: HashMap<String, NavSnapshot> = HashMap::new();

    let mut nav_stmt = nav_conn
        .prepare_cached(
            "
            SELECT nav
            FROM nav_history
            WHERE scheme_code = ?1
            ORDER BY nav_date DESC
            LIMIT 2
            ",
        )
        .map_err(|e| format!("Failed preparing NAV lookup query: {}", e))?;

    let mut isin_to_code_stmt = nav_conn
        .prepare_cached(
            "
            SELECT scheme_code
            FROM schemes
            WHERE isin_growth = ?1 OR isin_reinv = ?1
            LIMIT 1
            ",
        )
        .map_err(|e| format!("Failed preparing ISIN lookup query: {}", e))?;

    let mut load_for_code = |code: i64| -> Option<NavSnapshot> {
        if let Some(cached) = by_code.get(&code) {
            return Some(*cached);
        }
        let mut rows = nav_stmt.query([code]).ok()?;
        let latest: f64 = rows.next().ok()??.get(0).ok()?;
        let prev: f64 = match rows.next().ok()? {
            Some(r) => r.get(0).unwrap_or(latest),
            None => latest,
        };
        let snap = NavSnapshot {
            latest_nav: latest,
            prev_nav: prev,
        };
        by_code.insert(code, snap);
        Some(snap)
    };

    for tx in txs {
        if let Some(code) = tx.scheme_code {
            load_for_code(code);
        }

        let isin_clean = tx.isin.trim().to_uppercase();
        if !isin_clean.is_empty() && !by_isin.contains_key(&isin_clean) {
            let resolved_code = tx.scheme_code.or_else(|| {
                isin_to_code_stmt
                    .query_row([&isin_clean], |r| r.get::<_, i64>(0))
                    .ok()
            });

            if let Some(code) = resolved_code {
                if let Some(snap) = load_for_code(code) {
                    by_isin.insert(isin_clean, snap);
                }
            }
        }
    }

    trace!(
        schemes_by_code = by_code.len(),
        schemes_by_isin = by_isin.len(),
        "Fetched latest & previous NAV snapshots"
    );
    Ok((by_code, by_isin))
}

/// Computes live portfolio holdings using FIFO (First-In, First-Out) cost basis per `(folio, isin)`,
/// populating both active holdings (`funds`) and fully redeemed holdings (`exited_funds`),
/// separating unrealised gains from realised gains, alongside total absolute gain, 1-day delta, and XIRR.
pub fn calculate_dashboard(
    transactions: &[PortfolioTxRow],
    nav_by_code: &HashMap<i64, NavSnapshot>,
    nav_by_isin: &HashMap<String, NavSnapshot>,
) -> DashboardResponse {
    let _span = debug_span!("calculate_dashboard", tx_count = transactions.len()).entered();
    if transactions.is_empty() {
        return DashboardResponse {
            funds: Vec::new(),
            exited_funds: Vec::new(),
            overall_invested: 0.0,
            overall_current_value: 0.0,
            overall_unrealised_gain: 0.0,
            overall_realised_gain: 0.0,
            overall_gain: 0.0,
            overall_xirr: 0.0,
            overall_todays_gain: 0.0,
        };
    }

    struct HoldingAcc {
        folio: String,
        isin: String,
        scheme_code: Option<i64>,
        fund_name: String,
        category: Category,
        fifo_lots: VecDeque<FifoLot>,
        total_cost_sold: f64,
        realised_gain: f64,
        last_tx_nav: f64,
        cashflows: Vec<Payment>,
    }

    let mut holdings_map: HashMap<(String, String), HoldingAcc> = HashMap::new();
    let mut overall_cashflows: Vec<Payment> = Vec::new();
    let mut latest_valuation_date: Option<NaiveDate> = None;

    for tx in transactions {
        let parsed_date = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d").ok();
        let fallback_date = parsed_date.unwrap_or_else(|| chrono::Local::now().date_naive());

        let key = (tx.folio_no.clone(), tx.isin.trim().to_uppercase());
        let entry = holdings_map.entry(key).or_insert_with(|| HoldingAcc {
            folio: tx.folio_no.clone(),
            isin: tx.isin.trim().to_uppercase(),
            scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.clone(),
            category: parse_category(&tx.category),
            fifo_lots: VecDeque::new(),
            total_cost_sold: 0.0,
            realised_gain: 0.0,
            last_tx_nav: tx.nav,
            cashflows: Vec::new(),
        });

        if entry.scheme_code.is_none() && tx.scheme_code.is_some() {
            entry.scheme_code = tx.scheme_code;
        }
        if !tx.fund_name.is_empty() {
            entry.fund_name = tx.fund_name.clone();
        }
        if tx.nav > 0.0 {
            entry.last_tx_nav = tx.nav;
        }

        let signed_cashflow = if tx.units > 0.0 {
            let gross_cost = tx.gross_amount.abs();
            let unit_cost_nav = if tx.units > 0.0 {
                gross_cost / tx.units
            } else {
                tx.nav
            };
            entry.fifo_lots.push_back(FifoLot {
                purchase_date: fallback_date,
                purchase_nav: unit_cost_nav,
                units: tx.units,
                cost: gross_cost,
            });
            -gross_cost
        } else if is_reversal_candidate(tx, fallback_date, &entry.fifo_lots) {
            let (_, cancelled_cost, matched_date) =
                apply_reversal_to_fifo(&mut entry.fifo_lots, tx);
            if let Some(md) = matched_date {
                if let Some(pos) = entry
                    .cashflows
                    .iter()
                    .rposition(|p| p.date == md && (p.amount + cancelled_cost).abs() <= 1.0)
                {
                    entry.cashflows.remove(pos);
                }
                if let Some(pos) = overall_cashflows
                    .iter()
                    .rposition(|p| p.date == md && (p.amount + cancelled_cost).abs() <= 1.0)
                {
                    overall_cashflows.remove(pos);
                }
            }
            0.0
        } else if tx.units < 0.0 {
            let mut units_to_sell = tx.units.abs();
            let mut cost_sold = 0.0;

            while units_to_sell > 1e-9 {
                let Some(front) = entry.fifo_lots.front_mut() else {
                    break;
                };

                if front.units <= units_to_sell + 1e-9 {
                    cost_sold += front.cost;
                    units_to_sell = (units_to_sell - front.units).max(0.0);
                    entry.fifo_lots.pop_front();
                } else {
                    let fraction = units_to_sell / front.units;
                    let tranche_cost_sold = front.cost * fraction;
                    cost_sold += tranche_cost_sold;
                    front.units -= units_to_sell;
                    front.cost -= tranche_cost_sold;
                    units_to_sell = 0.0;
                }
            }

            let net_proceeds = tx.net_amount.abs();
            let gain = net_proceeds - cost_sold;
            entry.total_cost_sold += cost_sold;
            entry.realised_gain += gain;
            trace!(
                folio = %tx.folio_no,
                isin = %tx.isin,
                tx_date = %tx.tx_date,
                units_sold = tx.units.abs(),
                cost_sold,
                net_proceeds,
                realised_gain = gain,
                "Matched FIFO redemption in dashboard valuation"
            );
            net_proceeds
        } else if tx.tx_type.eq_ignore_ascii_case("DIVIDEND") {
            let div_inflow = tx.net_amount.abs();
            entry.realised_gain += div_inflow;
            div_inflow
        } else {
            -tx.gross_amount.abs()
        };

        if let Some(d) = parsed_date {
            if signed_cashflow.abs() > f64::EPSILON {
                let p = Payment {
                    date: d,
                    amount: signed_cashflow,
                };
                entry.cashflows.push(p);
                overall_cashflows.push(p);
            }

            if latest_valuation_date.map_or(true, |ld| d > ld) {
                latest_valuation_date = Some(d);
            }
        }
    }

    let today = chrono::Local::now().date_naive();
    let valuation_date = latest_valuation_date.map_or(today, |d| d.max(today));

    let mut active_funds: Vec<FundSummary> = Vec::new();
    let mut exited_funds: Vec<FundSummary> = Vec::new();
    let mut total_portfolio_value = 0.0;
    let mut total_invested = 0.0;
    let mut total_unrealised_gain = 0.0;
    let mut total_realised_gain = 0.0;
    let mut total_todays_gain = 0.0;

    for (_, mut acc) in holdings_map {
        let raw_units: f64 = acc.fifo_lots.iter().map(|l| l.units).sum();
        let remaining_cost: f64 = acc.fifo_lots.iter().map(|l| l.cost).sum();
        let is_active = raw_units > 0.0001;

        total_realised_gain += acc.realised_gain;

        if is_active {
            let snap = acc
                .scheme_code
                .and_then(|c| nav_by_code.get(&c).copied())
                .or_else(|| nav_by_isin.get(&acc.isin).copied())
                .unwrap_or(NavSnapshot {
                    latest_nav: acc.last_tx_nav,
                    prev_nav: acc.last_tx_nav,
                });

            let current_val = raw_units * snap.latest_nav;
            let invested = remaining_cost.max(0.0);
            let unrealised_gain = current_val - invested;
            let unrealised_gain_pct = if invested > 0.0 {
                (unrealised_gain / invested) * 100.0
            } else {
                0.0
            };
            let absolute_gain = unrealised_gain + acc.realised_gain;
            let absolute_gain_pct = if invested > 0.0 {
                (absolute_gain / invested) * 100.0
            } else {
                0.0
            };
            let todays_gain = raw_units * (snap.latest_nav - snap.prev_nav);

            let fund_xirr = if current_val > 0.0 && !acc.cashflows.is_empty() {
                acc.cashflows.push(Payment {
                    date: valuation_date,
                    amount: current_val,
                });
                compute_xirr_pct(&acc.cashflows)
            } else {
                0.0
            };

            total_portfolio_value += current_val;
            total_invested += invested;
            total_unrealised_gain += unrealised_gain;
            total_todays_gain += todays_gain;

            active_funds.push(FundSummary {
                isin: acc.isin,
                fund_name: acc.fund_name,
                category: acc.category,
                folio: acc.folio,
                is_active: true,
                active_units: round4(raw_units),
                amount_invested: round2(invested),
                current_value: round2(current_val),
                unrealised_gain: round2(unrealised_gain),
                unrealised_gain_pct: round2(unrealised_gain_pct),
                realised_gain: round2(acc.realised_gain),
                absolute_gain: round2(absolute_gain),
                absolute_gain_pct: round2(absolute_gain_pct),
                xirr: round2(fund_xirr),
                todays_gain: round2(todays_gain),
                todays_change_pct_of_total: 0.0,
            });
        } else {
            let fund_xirr = if !acc.cashflows.is_empty() {
                compute_xirr_pct(&acc.cashflows)
            } else {
                0.0
            };
            let exited_gain_pct = if acc.total_cost_sold > 0.0 {
                (acc.realised_gain / acc.total_cost_sold) * 100.0
            } else {
                0.0
            };

            exited_funds.push(FundSummary {
                isin: acc.isin,
                fund_name: acc.fund_name,
                category: acc.category,
                folio: acc.folio,
                is_active: false,
                active_units: 0.0,
                amount_invested: 0.0,
                current_value: 0.0,
                unrealised_gain: 0.0,
                unrealised_gain_pct: 0.0,
                realised_gain: round2(acc.realised_gain),
                absolute_gain: round2(acc.realised_gain),
                absolute_gain_pct: round2(exited_gain_pct),
                xirr: round2(fund_xirr),
                todays_gain: 0.0,
                todays_change_pct_of_total: 0.0,
            });
        }
    }

    active_funds.sort_by(|a, b| {
        b.current_value
            .partial_cmp(&a.current_value)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    exited_funds.sort_by(|a, b| {
        b.realised_gain
            .partial_cmp(&a.realised_gain)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    if total_portfolio_value > 0.0 {
        for fund in &mut active_funds {
            fund.todays_change_pct_of_total =
                round2((fund.todays_gain / total_portfolio_value) * 100.0);
        }
    }

    let overall_xirr = if total_portfolio_value > 0.0 && !overall_cashflows.is_empty() {
        overall_cashflows.push(Payment {
            date: valuation_date,
            amount: total_portfolio_value,
        });
        compute_xirr_pct(&overall_cashflows)
    } else {
        0.0
    };

    DashboardResponse {
        funds: active_funds,
        exited_funds,
        overall_invested: round2(total_invested),
        overall_current_value: round2(total_portfolio_value),
        overall_unrealised_gain: round2(total_unrealised_gain),
        overall_realised_gain: round2(total_realised_gain),
        overall_gain: round2(total_unrealised_gain + total_realised_gain),
        overall_xirr: round2(overall_xirr),
        overall_todays_gain: round2(total_todays_gain),
    }
}

// ============================================================================
// FIFO LOT-LEVEL CAPITAL GAINS + TAX HARVESTING ENGINE (INDIAN INCOME TAX)
// ============================================================================

/// Computes Indian Financial Year label (`"2026-27"`) for a given date (`Apr 1` to `Mar 31`).
pub fn indian_financial_year(date: NaiveDate) -> String {
    let year = date.year();
    if date.month() >= 4 {
        format!("{}-{:02}", year, (year + 1) % 100)
    } else {
        format!("{}-{:02}", year - 1, year % 100)
    }
}

/// Adds `months` calendar months to `date`, clamping to the last valid day of the target month
/// (e.g., `2024-02-29 + 12 months -> 2025-02-28`).
fn add_calendar_months(date: NaiveDate, months: u32) -> NaiveDate {
    let total_months = (date.year() as u32) * 12 + (date.month() - 1) + months;
    let target_year = (total_months / 12) as i32;
    let target_month = (total_months % 12) + 1;

    let max_day = match target_month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let is_leap =
                (target_year % 4 == 0 && target_year % 100 != 0) || (target_year % 400 == 0);
            if is_leap { 29 } else { 28 }
        }
        _ => 28,
    };

    NaiveDate::from_ymd_opt(target_year, target_month, date.day().min(max_day)).unwrap_or(date)
}

/// Classifies a matched FIFO lot into `STCG` or `LTCG` under Indian Income Tax rules.
fn classify_indian_capital_gain(
    category: &Category,
    purchase_date: NaiveDate,
    sale_date: NaiveDate,
) -> (GainTerm, &'static str) {
    let apr_2023 = NaiveDate::from_ymd_opt(2023, 4, 1).unwrap();
    let jul_23_2024 = NaiveDate::from_ymd_opt(2024, 7, 23).unwrap();

    match category {
        Category::Equity => {
            let cutoff = add_calendar_months(purchase_date, 12);
            if sale_date > cutoff {
                (GainTerm::LTCG, "Equity > 12 months (Sec 112A)")
            } else {
                (GainTerm::STCG, "Equity <= 12 months (Sec 111A)")
            }
        }
        Category::Debt => {
            if purchase_date >= apr_2023 {
                (GainTerm::STCG, "Debt acquired >= 01-Apr-2023 (Sec 50AA)")
            } else {
                let req_months = if sale_date >= jul_23_2024 { 24 } else { 36 };
                let cutoff = add_calendar_months(purchase_date, req_months);
                if sale_date > cutoff {
                    (GainTerm::LTCG, "Debt acquired < 01-Apr-2023 (> cutoff)")
                } else {
                    (GainTerm::STCG, "Debt acquired < 01-Apr-2023 (<= cutoff)")
                }
            }
        }
        Category::Hybrid | Category::Other => {
            let req_months = if sale_date >= jul_23_2024 { 24 } else { 36 };
            let cutoff = add_calendar_months(purchase_date, req_months);
            if sale_date > cutoff {
                (GainTerm::LTCG, "Hybrid/Other > 24m (post-Jul 2024)")
            } else {
                (GainTerm::STCG, "Hybrid/Other <= 24m")
            }
        }
    }
}

/// Generates complete FIFO lot-level realised capital gains (STCG vs. LTCG),
/// optionally filtered to a specific Indian Financial Year (e.g. `"2026-27"`),
/// AND computes FIFO-safe Equity LTCG tax-harvesting opportunities for the current FY.
///
/// How Tax-Harvesting Safety Works:
/// - Under FIFO, redeeming units from a `(folio, isin)` ALWAYS sells the oldest remaining tranches first.
/// - Therefore, for each active Equity holding, we scan its remaining FIFO queue strictly from front to back:
///   - As soon as we hit the FIRST lot whose holding period is `<= 12 months` (STCG), we **STOP** scanning
///     that folio so we never accidentally sell into STCG units.
///   - Any profitable LTCG-eligible tranches encountered before that STCG boundary are eligible to harvest,
///     and we greedily select full or partial units up to `remaining_exemption_headroom`
///     (default `₹1,25,000` under Sec 112A, or any custom `exemption_limit` passed by the caller).
pub fn calculate_capital_gains(
    transactions: &[PortfolioTxRow],
    nav_by_code: &HashMap<i64, NavSnapshot>,
    nav_by_isin: &HashMap<String, NavSnapshot>,
    fy_filter: Option<&str>,
    custom_exemption_limit: Option<f64>,
) -> CapitalGainsResponse {
    let _span = debug_span!(
        "calculate_capital_gains",
        tx_count = transactions.len(),
        ?fy_filter,
        ?custom_exemption_limit
    )
    .entered();
    let normalized_fy = fy_filter
        .map(|s| {
            s.trim()
                .trim_start_matches("FY")
                .trim_start_matches("fy")
                .trim()
                .to_string()
        })
        .filter(|s| !s.is_empty());

    let annual_limit = custom_exemption_limit
        .filter(|v| *v > 0.0)
        .unwrap_or(DEFAULT_SEC_112A_EXEMPTION_LIMIT);

    struct ActiveQueueMeta {
        folio: String,
        isin: String,
        scheme_code: Option<i64>,
        fund_name: String,
        category: Category,
        last_tx_nav: f64,
        lots: VecDeque<FifoLot>,
    }

    let mut queues: HashMap<(String, String), ActiveQueueMeta> = HashMap::new();
    let mut all_lots: Vec<CapitalGainLot> = Vec::new();
    let mut fy_set: BTreeSet<String> = BTreeSet::new();

    for tx in transactions {
        let Ok(tx_date) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else {
            continue;
        };

        let isin_clean = tx.isin.trim().to_uppercase();
        let key = (tx.folio_no.clone(), isin_clean.clone());
        let category = parse_category(&tx.category);

        let entry = queues.entry(key).or_insert_with(|| ActiveQueueMeta {
            folio: tx.folio_no.clone(),
            isin: isin_clean.clone(),
            scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.clone(),
            category: category.clone(),
            last_tx_nav: tx.nav,
            lots: VecDeque::new(),
        });

        if entry.scheme_code.is_none() && tx.scheme_code.is_some() {
            entry.scheme_code = tx.scheme_code;
        }
        if !tx.fund_name.is_empty() {
            entry.fund_name = tx.fund_name.clone();
        }
        if tx.nav > 0.0 {
            entry.last_tx_nav = tx.nav;
        }

        if tx.units > 0.0 {
            let gross_cost = tx.gross_amount.abs();
            let unit_cost_nav = if tx.units > 0.0 {
                gross_cost / tx.units
            } else {
                tx.nav
            };
            entry.lots.push_back(FifoLot {
                purchase_date: tx_date,
                purchase_nav: unit_cost_nav,
                units: tx.units,
                cost: gross_cost,
            });
        } else if is_reversal_candidate(tx, tx_date, &entry.lots) {
            apply_reversal_to_fifo(&mut entry.lots, tx);
            continue;
        } else if tx.units < 0.0 {
            let total_sold_units = tx.units.abs();
            let total_net_proceeds = tx.net_amount.abs();
            let total_stt = tx.stt.abs();
            let sale_fy = indian_financial_year(tx_date);
            fy_set.insert(sale_fy.clone());

            let mut remaining_to_sell = total_sold_units;

            while remaining_to_sell > 1e-9 {
                let Some(front) = entry.lots.front_mut() else {
                    break;
                };

                let (matched_units, matched_cost, purchase_date, purchase_nav) =
                    if front.units <= remaining_to_sell + 1e-9 {
                        let u = front.units;
                        let c = front.cost;
                        let pd = front.purchase_date;
                        let pnav = front.purchase_nav;
                        remaining_to_sell = (remaining_to_sell - u).max(0.0);
                        entry.lots.pop_front();
                        (u, c, pd, pnav)
                    } else {
                        let u = remaining_to_sell;
                        let frac = u / front.units;
                        let c = front.cost * frac;
                        let pd = front.purchase_date;
                        let pnav = front.purchase_nav;
                        front.units -= u;
                        front.cost -= c;
                        remaining_to_sell = 0.0;
                        (u, c, pd, pnav)
                    };

                let sale_share = if total_sold_units > 0.0 {
                    matched_units / total_sold_units
                } else {
                    0.0
                };
                let matched_proceeds = total_net_proceeds * sale_share;
                let matched_stt = total_stt * sale_share;
                let cap_gain = matched_proceeds - matched_cost;
                let holding_days = (tx_date - purchase_date).num_days();
                let (gain_term, rule_note) =
                    classify_indian_capital_gain(&category, purchase_date, tx_date);

                trace!(
                    fy = %sale_fy,
                    folio = %tx.folio_no,
                    isin = %isin_clean,
                    %purchase_date,
                    sale_date = %tx_date,
                    holding_days,
                    ?gain_term,
                    units = round4(matched_units),
                    cost = round2(matched_cost),
                    proceeds = round2(matched_proceeds),
                    gain = round2(cap_gain),
                    "Matched FIFO capital gain lot"
                );
                all_lots.push(CapitalGainLot {
                    financial_year: sale_fy.clone(),
                    folio: tx.folio_no.clone(),
                    isin: isin_clean.clone(),
                    fund_name: tx.fund_name.clone(),
                    category: category.clone(),
                    purchase_date: purchase_date.format("%Y-%m-%d").to_string(),
                    sale_date: tx_date.format("%Y-%m-%d").to_string(),
                    holding_days,
                    gain_term,
                    tax_rule_note: rule_note.to_string(),
                    units_sold: round4(matched_units),
                    purchase_nav: round4(purchase_nav),
                    sale_nav: round4(tx.nav),
                    cost_of_acquisition: round2(matched_cost),
                    net_sale_consideration: round2(matched_proceeds),
                    stt_paid: round2(matched_stt),
                    capital_gain: round2(cap_gain),
                });
            }
        }
    }

    // 1. Compute already-realised Equity LTCG in the current Financial Year
    let today = chrono::Local::now().date_naive();
    let current_fy = indian_financial_year(today);
    fy_set.insert(current_fy.clone());

    let already_realised_eq_ltcg_this_fy: f64 = all_lots
        .iter()
        .filter(|l| {
            l.financial_year == current_fy
                && matches!(l.category, Category::Equity)
                && l.gain_term == GainTerm::LTCG
        })
        .map(|l| l.capital_gain)
        .sum();

    let remaining_headroom = (annual_limit - already_realised_eq_ltcg_this_fy).max(0.0);

    // 2. Scan active Equity FIFO queues strictly from oldest to newest to find LTCG lots
    //    that can be harvested WITHOUT ever crossing into <= 12 month STCG lots.
    struct EligibleHarvestLot {
        folio: String,
        isin: String,
        fund_name: String,
        purchase_date: NaiveDate,
        ltcg_eligible_since: NaiveDate,
        holding_days: i64,
        units: f64,
        purchase_nav: f64,
        latest_nav: f64,
        cost_per_unit: f64,
        gain_per_unit: f64,
        total_gain: f64,
    }

    let mut eligible_ltcg_lots: Vec<EligibleHarvestLot> = Vec::new();
    let mut total_eligible_unrealised_ltcg = 0.0;

    for (_, q) in queues {
        if !matches!(q.category, Category::Equity) {
            continue;
        }
        let active_units: f64 = q.lots.iter().map(|l| l.units).sum();
        if active_units <= 0.0001 {
            continue;
        }

        let latest_nav = q
            .scheme_code
            .and_then(|c| nav_by_code.get(&c).map(|s| s.latest_nav))
            .or_else(|| nav_by_isin.get(&q.isin).map(|s| s.latest_nav))
            .unwrap_or(q.last_tx_nav);

        if latest_nav <= 0.0 {
            continue;
        }

        // Walk FIFO queue from front (oldest) to back (newest)
        for lot in &q.lots {
            let cutoff_12m = add_calendar_months(lot.purchase_date, 12);
            // FIFO GUARD: As soon as we reach the first STCG lot (<= 12m), stop immediately!
            // Redeeming any further units in this folio would sell STCG units first/next.
            if today <= cutoff_12m {
                trace!(
                    folio = %q.folio,
                    isin = %q.isin,
                    purchase_date = %lot.purchase_date,
                    %cutoff_12m,
                    "Tax-harvest scan hit STCG boundary; stopping queue scan for folio"
                );
                break;
            }

            let cost_per_unit = if lot.units > 0.0 {
                lot.cost / lot.units
            } else {
                lot.purchase_nav
            };
            let gain_per_unit = latest_nav - cost_per_unit;
            let lot_gain = lot.units * gain_per_unit;

            // Only harvest profitable LTCG lots (skip underwater lots unless offsetting gains)
            if gain_per_unit > 0.0001 && lot_gain > 1.0 {
                let eligible_since = cutoff_12m + chrono::Duration::days(1);
                total_eligible_unrealised_ltcg += lot_gain;

                eligible_ltcg_lots.push(EligibleHarvestLot {
                    folio: q.folio.clone(),
                    isin: q.isin.clone(),
                    fund_name: q.fund_name.clone(),
                    purchase_date: lot.purchase_date,
                    ltcg_eligible_since: eligible_since,
                    holding_days: (today - lot.purchase_date).num_days(),
                    units: lot.units,
                    purchase_nav: lot.purchase_nav,
                    latest_nav,
                    cost_per_unit,
                    gain_per_unit,
                    total_gain: lot_gain,
                });
            }
        }
    }

    // Sort oldest purchase dates first (preserving strict FIFO order within any single folio)
    eligible_ltcg_lots.sort_by(|a, b| {
        a.purchase_date
            .cmp(&b.purchase_date)
            .then_with(|| a.folio.cmp(&b.folio))
    });

    // Greedily allocate redemption units (full or partial lot) up to `remaining_headroom`
    let mut headroom_left = remaining_headroom;
    let mut candidates: Vec<TaxHarvestCandidate> = Vec::new();
    let mut recommended_harvest_gain = 0.0;
    let mut recommended_redemption_amount = 0.0;

    for item in eligible_ltcg_lots {
        if headroom_left <= 1.0 {
            break;
        }

        let (redeem_units, is_partial) = if item.total_gain <= headroom_left {
            (item.units, false)
        } else {
            // Partial lot redemption to harvest exact remaining exemption headroom
            let exact_units = (headroom_left / item.gain_per_unit).min(item.units);
            (exact_units, true)
        };

        if redeem_units <= 0.0001 {
            continue;
        }

        let cost_basis = redeem_units * item.cost_per_unit;
        let redeem_val = redeem_units * item.latest_nav;
        let gain_harvested = redeem_units * item.gain_per_unit;

        headroom_left = (headroom_left - gain_harvested).max(0.0);
        recommended_harvest_gain += gain_harvested;
        recommended_redemption_amount += redeem_val;
        trace!(
            folio = %item.folio,
            isin = %item.isin,
            purchase_date = %item.purchase_date,
            redeem_units = round4(redeem_units),
            is_partial,
            gain_harvested = round2(gain_harvested),
            headroom_left = round2(headroom_left),
            "Selected FIFO-safe LTCG harvest tranche"
        );

        candidates.push(TaxHarvestCandidate {
            folio: item.folio,
            isin: item.isin,
            fund_name: item.fund_name,
            purchase_date: item.purchase_date.format("%Y-%m-%d").to_string(),
            ltcg_eligible_since: item.ltcg_eligible_since.format("%Y-%m-%d").to_string(),
            holding_days: item.holding_days,
            total_lot_units: round4(item.units),
            suggested_redeem_units: round4(redeem_units),
            is_partial_lot: is_partial,
            purchase_nav: round4(item.purchase_nav),
            latest_nav: round4(item.latest_nav),
            cost_basis_of_suggested: round2(cost_basis),
            redemption_value_of_suggested: round2(redeem_val),
            estimated_ltcg_harvested: round2(gain_harvested),
        });
    }

    let mut notes = vec![
        format!(
            "Statutory Section 112A Equity LTCG exemption limit is ₹1,25,000/FY (configured limit: ₹{:.2}).",
            annual_limit
        ),
        "FIFO Safeguard: Only tranches held > 12 months at the front of each folio's FIFO queue are suggested; scanning stops before any <= 12-month STCG lot.".to_string(),
        "Reinvestment Note: In Indian mutual funds, you can immediately reinvest harvested proceeds on the same/next day (there is no wash-sale disallowance rule on LTCG harvesting in India), resetting your cost basis higher.".to_string(),
    ];
    if custom_exemption_limit.is_some() {
        notes.push(
            "Custom exemption limit applied via query parameter; verify against your total LTCG across equities and mutual funds.".to_string(),
        );
    }

    let tax_harvesting = TaxHarvestingSummary {
        current_fy,
        annual_ltcg_exemption_limit: round2(annual_limit),
        already_realised_equity_ltcg_this_fy: round2(already_realised_eq_ltcg_this_fy),
        remaining_exemption_headroom: round2(remaining_headroom),
        total_eligible_unrealised_ltcg: round2(total_eligible_unrealised_ltcg),
        recommended_harvest_gain: round2(recommended_harvest_gain),
        recommended_redemption_amount: round2(recommended_redemption_amount),
        unused_headroom_after_harvest: round2(headroom_left),
        candidates,
        notes,
    };

    // 3. Filter historical realised lots by requested Financial Year (if specified)
    let filtered_lots: Vec<CapitalGainLot> = match &normalized_fy {
        Some(target_fy) => all_lots
            .into_iter()
            .filter(|l| l.financial_year == *target_fy)
            .collect(),
        None => all_lots,
    };

    let mut summary = CapitalGainsSummary::default();
    for lot in &filtered_lots {
        summary.total_stt_paid += lot.stt_paid;
        match (&lot.category, lot.gain_term) {
            (Category::Equity, GainTerm::STCG) => summary.equity_stcg += lot.capital_gain,
            (Category::Equity, GainTerm::LTCG) => summary.equity_ltcg += lot.capital_gain,
            (Category::Debt, GainTerm::STCG) => summary.debt_stcg += lot.capital_gain,
            (Category::Debt, GainTerm::LTCG) => summary.debt_ltcg += lot.capital_gain,
            (_, GainTerm::STCG) => summary.other_stcg += lot.capital_gain,
            (_, GainTerm::LTCG) => summary.other_ltcg += lot.capital_gain,
        }
    }

    summary.equity_stcg = round2(summary.equity_stcg);
    summary.equity_ltcg = round2(summary.equity_ltcg);
    summary.debt_stcg = round2(summary.debt_stcg);
    summary.debt_ltcg = round2(summary.debt_ltcg);
    summary.other_stcg = round2(summary.other_stcg);
    summary.other_ltcg = round2(summary.other_ltcg);
    summary.total_stcg = round2(summary.equity_stcg + summary.debt_stcg + summary.other_stcg);
    summary.total_ltcg = round2(summary.equity_ltcg + summary.debt_ltcg + summary.other_ltcg);
    summary.total_capital_gain = round2(summary.total_stcg + summary.total_ltcg);
    summary.total_stt_paid = round2(summary.total_stt_paid);

    let available_financial_years: Vec<String> = fy_set.into_iter().rev().collect();
    debug!(
        realised_lots = filtered_lots.len(),
        total_stcg = summary.total_stcg,
        total_ltcg = summary.total_ltcg,
        harvest_candidates = tax_harvesting.candidates.len(),
        recommended_harvest = tax_harvesting.recommended_harvest_gain,
        "Completed capital gains and tax-harvesting calculation"
    );

    CapitalGainsResponse {
        financial_year_filter: normalized_fy,
        available_financial_years,
        summary,
        lots: filtered_lots,
        tax_harvesting,
    }
}

fn compute_xirr_pct(payments: &Vec<Payment>) -> f64 {
    match compute(payments) {
        Ok(rate) if rate.is_finite() => rate * 100.0,
        _ => 0.0,
    }
}

fn parse_category(raw: &str) -> Category {
    match raw.trim().to_lowercase().as_str() {
        "equity" => Category::Equity,
        "debt" => Category::Debt,
        "hybrid" => Category::Hybrid,
        _ => Category::Other,
    }
}

#[inline]
fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

#[inline]
fn round4(val: f64) -> f64 {
    (val * 10000.0).round() / 10000.0
}

/// Computes a sliceable, filterable daily/weekly/monthly time-series for the frontend
/// performance combo chart (`Invested Amount` line, `Current Value` line, `Daily Change`
/// green/red bars, rolling `XIRR`, and `Update Status`).
///
/// Key Accuracy Guarantees:
/// 1. Fund/Category/Folio/Active filters are applied BEFORE building the timeline so
///    `invested_amount`, `current_value`, `daily_change`, and `xirr` reflect the exact
///    selected subset of funds.
/// 2. Date filters (`from` / `period`) slice the returned `series` AFTER accumulating
///    from the earliest transaction date, so `invested_amount` and `xirr` on day 1 of a
///    zoomed window (e.g. `1Y` or `2024-01-01`) are 100% exact.
/// 3. When `interval` is `weekly` or `monthly`, `daily_change` is aggregated over that bucket
///    (period P&L delta) while `invested_amount`, `current_value`, and `xirr` show the
///    exact bucket-end snapshot.
pub fn calculate_portfolio_history(
    transactions: &[PortfolioTxRow],
    nav_histories: &HashMap<String, std::collections::BTreeMap<NaiveDate, f64>>,
    params: &crate::models::analytics::PortfolioHistoryParams,
) -> Result<crate::models::analytics::PortfolioHistoryResponse, String> {
    let _span = debug_span!(
        "calculate_portfolio_history",
        tx_count = transactions.len(),
        period = ?params.period,
        interval = ?params.interval,
        isin = ?params.isin,
        category = ?params.category,
        active_only = ?params.active_only
    )
    .entered();
    use crate::models::analytics::{
        ChartFundOption, PortfolioHistoryPoint, PortfolioHistoryResponse, PortfolioHistorySummary,
    };
    use chrono::{Datelike, Weekday};
    use std::collections::{BTreeMap, BTreeSet};

    if transactions.is_empty() {
        return Err("No portfolio transactions available".to_string());
    }

    // Parse comma-separated filter lists
    let isin_filter: Option<BTreeSet<String>> = params.isin.as_ref().and_then(|raw| {
        let set: BTreeSet<String> = raw
            .split(',')
            .map(|s| s.trim().to_uppercase())
            .filter(|s| !s.is_empty())
            .collect();
        if set.is_empty() { None } else { Some(set) }
    });

    let folio_filter: Option<BTreeSet<String>> = params.folio.as_ref().and_then(|raw| {
        let set: BTreeSet<String> = raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if set.is_empty() { None } else { Some(set) }
    });

    let category_filter: Option<BTreeSet<String>> = params.category.as_ref().and_then(|raw| {
        let set: BTreeSet<String> = raw
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if set.is_empty() { None } else { Some(set) }
    });

    // 1. Group transactions by (folio, isin) to inspect active status & metadata
    #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct HKey {
        folio: String,
        isin: String,
    }

    struct HMeta {
        folio: String,
        isin: String,
        scheme_code: Option<i64>,
        fund_name: String,
        category: String,
        first_tx_date: NaiveDate,
        total_units: f64,
        last_tx_nav: f64,
    }

    let mut all_holdings: BTreeMap<HKey, HMeta> = BTreeMap::new();

    for tx in transactions {
        let Ok(d) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else {
            continue;
        };
        let isin = tx.isin.trim().to_uppercase();
        let folio = tx.folio_no.trim().to_string();
        let key = HKey {
            folio: folio.clone(),
            isin: isin.clone(),
        };

        let meta = all_holdings.entry(key).or_insert_with(|| HMeta {
            folio,
            isin,
            scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.trim().to_string(),
            category: if tx.category.trim().is_empty() {
                "Other".to_string()
            } else {
                tx.category.trim().to_string()
            },
            first_tx_date: d,
            total_units: 0.0,
            last_tx_nav: tx.nav,
        });

        if d < meta.first_tx_date {
            meta.first_tx_date = d;
        }
        if !tx.fund_name.trim().is_empty() {
            meta.fund_name = tx.fund_name.trim().to_string();
        }
        if meta.scheme_code.is_none() {
            meta.scheme_code = tx.scheme_code;
        }
        meta.total_units += tx.units;
        if tx.nav > 0.0 {
            meta.last_tx_nav = tx.nav;
        }
    }

    // Build `available_funds` list (filtered by category/folio/active_only, so UI dropdowns
    // stay populated even when a specific ISIN is selected) and determine selected keys.
    let mut available_funds: Vec<ChartFundOption> = Vec::new();
    let mut selected_keys: BTreeSet<HKey> = BTreeSet::new();

    for (key, meta) in &all_holdings {
        let clean_units = if meta.total_units.abs() < 1e-4 {
            0.0
        } else {
            meta.total_units
        };
        let is_active = clean_units > 0.0001;

        if let Some(req_active) = params.active_only
            && is_active != req_active
        {
            continue;
        }
        if let Some(ref cats) = category_filter
            && !cats.contains(&meta.category.to_lowercase())
        {
            continue;
        }
        if let Some(ref folios) = folio_filter
            && !folios.contains(&meta.folio)
        {
            continue;
        }

        let latest_nav = nav_histories
            .get(&meta.isin)
            .and_then(|h| h.values().next_back().copied())
            .unwrap_or(meta.last_tx_nav);
        let cur_val = if is_active && latest_nav > 0.0 {
            clean_units * latest_nav
        } else {
            0.0
        };

        available_funds.push(ChartFundOption {
            folio: meta.folio.clone(),
            isin: meta.isin.clone(),
            scheme_code: meta.scheme_code,
            fund_name: meta.fund_name.clone(),
            category: meta.category.clone(),
            is_active,
            current_units: round4(clean_units),
            current_value: round2(cur_val),
        });

        if let Some(ref isins) = isin_filter
            && !isins.contains(&meta.isin)
        {
            continue;
        }

        selected_keys.insert(key.clone());
    }

    available_funds.sort_by(|a, b| {
        b.is_active
            .cmp(&a.is_active)
            .then_with(|| {
                b.current_value
                    .partial_cmp(&a.current_value)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.fund_name.cmp(&b.fund_name))
    });

    if selected_keys.is_empty() {
        return Err("No funds matched the selected chart filters".to_string());
    }

    // 2. Aggregate transactions per selected fund & date
    #[derive(Default, Clone)]
    struct DayAgg {
        cashflow: f64,
        units: f64,
        tx_nav: Option<f64>,
    }

    let mut tx_grid: HashMap<HKey, BTreeMap<NaiveDate, DayAgg>> = HashMap::new();
    let mut tx_dates: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut min_date: Option<NaiveDate> = None;
    let mut max_date: Option<NaiveDate> = None;

    for tx in transactions {
        let Ok(d) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else {
            continue;
        };
        let key = HKey {
            folio: tx.folio_no.trim().to_string(),
            isin: tx.isin.trim().to_uppercase(),
        };
        if !selected_keys.contains(&key) {
            continue;
        }

        min_date = Some(min_date.map_or(d, |m| m.min(d)));
        max_date = Some(max_date.map_or(d, |m| m.max(d)));
        tx_dates.insert(d);

        let is_rev = has_reversal_keyword(tx)
            || (tx.units < -1e-9
                && transactions.iter().any(|other| {
                    other.folio_no == tx.folio_no
                        && other.isin.eq_ignore_ascii_case(&tx.isin)
                        && other.units > 1e-9
                        && (other.units - tx.units.abs()).abs() <= 1e-4
                        && (other.gross_amount.abs() - tx.gross_amount.abs()).abs() <= 1.00
                        && NaiveDate::parse_from_str(other.tx_date.trim(), "%Y-%m-%d")
                            .map(|od| (d - od).num_days().abs() <= 15)
                            .unwrap_or(false)
                }));

        let cf = if is_rev && tx.units < 0.0 {
            tx.gross_amount.abs()
        } else if tx.units > 0.0 {
            -tx.gross_amount.abs()
        } else if tx.units < 0.0 {
            tx.net_amount.abs()
        } else if tx.tx_type.eq_ignore_ascii_case("DIVIDEND") {
            tx.net_amount.abs()
        } else {
            -tx.gross_amount.abs()
        };

        let agg = tx_grid.entry(key).or_default().entry(d).or_default();
        agg.cashflow += cf;
        agg.units += tx.units;
        if tx.nav > 0.0 {
            agg.tx_nav = Some(tx.nav);
        }
    }

    let Some(start_date) = min_date else {
        return Err("No valid transaction dates found for selected funds".to_string());
    };

    let today = chrono::Local::now().date_naive();
    let filter_to = params
        .to
        .as_deref()
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    let mut end_date = max_date.unwrap_or(today).max(today);
    if let Some(ft) = filter_to {
        end_date = end_date.min(ft);
    }

    // Resolve `from` date either explicitly or via `period` preset (`1M`, `3M`, `6M`, `YTD`, `1Y`, `3Y`, `5Y`, `ALL`)
    let explicit_from = params
        .from
        .as_deref()
        .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());

    let effective_from: Option<NaiveDate> = explicit_from.or_else(|| {
        let p = params.period.as_deref()?.trim().to_uppercase();
        match p.as_str() {
            "1M" => Some(end_date - chrono::Duration::days(30)),
            "3M" => Some(end_date - chrono::Duration::days(90)),
            "6M" => Some(end_date - chrono::Duration::days(180)),
            "YTD" => NaiveDate::from_ymd_opt(end_date.year(), 1, 1),
            "1Y" => Some(end_date - chrono::Duration::days(365)),
            "3Y" => Some(end_date - chrono::Duration::days(365 * 3)),
            "5Y" => Some(end_date - chrono::Duration::days(365 * 5)),
            _ => None, // "ALL" or unknown
        }
    });

    // Build weekday + NAV + tx date timeline
    let mut nav_dates: BTreeSet<NaiveDate> = BTreeSet::new();
    for key in &selected_keys {
        if let Some(hist) = nav_histories.get(&key.isin) {
            for &d in hist.keys() {
                if d >= start_date && d <= end_date {
                    nav_dates.insert(d);
                }
            }
        }
    }

    let mut timeline: Vec<NaiveDate> = Vec::new();
    let mut cursor = start_date;
    while cursor <= end_date {
        let is_weekday = !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun);
        if is_weekday || tx_dates.contains(&cursor) || nav_dates.contains(&cursor) {
            timeline.push(cursor);
        }
        cursor += chrono::Duration::days(1);
    }

    // 3. Walk timeline day-by-day to compute exact running balances, values, daily P&L delta, and XIRR
    struct RunState {
        units: f64,
        cum_cf: f64,
        last_nav: f64,
    }

    let ordered_keys: Vec<HKey> = selected_keys.into_iter().collect();
    let mut states: Vec<RunState> = ordered_keys
        .iter()
        .map(|_| RunState {
            units: 0.0,
            cum_cf: 0.0,
            last_nav: 0.0,
        })
        .collect();

    let mut xirr_cfs: Vec<(f64, f64)> = Vec::new();
    let mut warm_rate: f64 = 0.12;
    let mut prev_pnl: Option<f64> = None;
    let mut prev_val: Option<f64> = None;

    let mut daily_points: Vec<PortfolioHistoryPoint> = Vec::new();

    for &day in &timeline {
        let mut day_cf = 0.0;
        let mut day_cum_cf = 0.0;
        let mut day_val = 0.0;
        let mut active_total = 0usize;
        let mut active_with_nav = 0usize;

        for (i, key) in ordered_keys.iter().enumerate() {
            let st = &mut states[i];

            if let Some(f_txs) = tx_grid.get(key)
                && let Some(agg) = f_txs.get(&day)
            {
                day_cf += agg.cashflow;
                st.units += agg.units;
                if st.units.abs() < 1e-6 {
                    st.units = 0.0;
                }
                st.cum_cf += agg.cashflow;
                if let Some(n) = agg.tx_nav {
                    st.last_nav = n;
                }
            }

            if let Some(hist) = nav_histories.get(&key.isin)
                && let Some(&nav_val) = hist.get(&day)
            {
                st.last_nav = nav_val;
            }

            if st.units > 0.0001 {
                active_total += 1;
                if st.last_nav > 0.0 {
                    active_with_nav += 1;
                    day_val += st.units * st.last_nav;
                }
            }

            day_cum_cf += st.cum_cf;
        }

        if day_cf.abs() > 1e-6 {
            xirr_cfs.push(((day - start_date).num_days() as f64, day_cf));
        }

        let invested = (-day_cum_cf).max(0.0);
        let pnl = day_val - (-day_cum_cf);
        let daily_chg = prev_pnl.map_or(0.0, |p| pnl - p);
        let daily_chg_pct = match prev_val {
            Some(pv) if pv > 1.0 => (daily_chg / pv) * 100.0,
            _ => 0.0,
        };
        prev_pnl = Some(pnl);
        prev_val = Some(day_val);

        let abs_gain_pct = if invested > 1.0 {
            (pnl / invested) * 100.0
        } else {
            0.0
        };

        let elapsed = (day - start_date).num_days() as f64;
        let xirr_pct = if day_val > 1.0 && elapsed >= 1.0 && !xirr_cfs.is_empty() {
            if let Some(r) = solve_warm_xirr(&xirr_cfs, elapsed, day_val, warm_rate) {
                warm_rate = r;
                r * 100.0
            } else {
                0.0
            }
        } else {
            0.0
        };

        let status = if active_total == 0 {
            "Exited All"
        } else if active_with_nav >= active_total {
            "All Fund Values Updated"
        } else {
            "Partial Fund NAV"
        };

        if let Some(ff) = effective_from
            && day < ff
        {
            continue;
        }

        let cal_q = ((day.month() - 1) / 3) + 1;
        daily_points.push(PortfolioHistoryPoint {
            date: day.format("%Y-%m-%d").to_string(),
            fy: indian_financial_year(day),
            quarter: format!("{} Q{}", day.year(), cal_q),
            daily_cashflow: round2(day_cf),
            invested_amount: round2(-day_cum_cf),
            current_value: round2(day_val),
            profit_loss: round2(pnl),
            daily_change: round2(daily_chg),
            daily_change_pct: round2(daily_chg_pct),
            absolute_gain_pct: round2(abs_gain_pct),
            xirr: round2(xirr_pct),
            update_status: status.to_string(),
        });
    }

    // 4. Optional downsampling (`daily`, `weekly`, `monthly`)
    let interval_clean = params
        .interval
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_else(|| "daily".to_string());

    let (applied_interval, series) = match interval_clean.as_str() {
        "weekly" => ("weekly".to_string(), downsample_series(&daily_points, true)),
        "monthly" => (
            "monthly".to_string(),
            downsample_series(&daily_points, false),
        ),
        _ => ("daily".to_string(), daily_points),
    };

    if series.is_empty() {
        return Err("No chart data points available in the requested date range".to_string());
    }

    let first = &series[0];
    let last = series.last().unwrap();
    let max_daily_gain = series
        .iter()
        .map(|p| p.daily_change)
        .fold(0.0_f64, f64::max);
    let max_daily_loss = series
        .iter()
        .map(|p| p.daily_change)
        .fold(0.0_f64, f64::min);

    let summary = PortfolioHistorySummary {
        start_date: first.date.clone(),
        end_date: last.date.clone(),
        total_points: series.len(),
        starting_value: first.current_value,
        ending_invested: last.invested_amount,
        ending_value: last.current_value,
        ending_profit_loss: last.profit_loss,
        ending_absolute_gain_pct: last.absolute_gain_pct,
        ending_xirr: last.xirr,
        max_daily_gain: round2(max_daily_gain),
        max_daily_loss: round2(max_daily_loss),
        update_status: last.update_status.clone(),
    };

    debug!(
        %applied_interval,
        points = series.len(),
        start_date = %summary.start_date,
        end_date = %summary.end_date,
        ending_value = summary.ending_value,
        ending_xirr = summary.ending_xirr,
        "Generated portfolio history series"
    );
    Ok(PortfolioHistoryResponse {
        applied_interval,
        summary,
        available_funds,
        series,
    })
}

/// Downsamples daily points into weekly (ISO week) or monthly (`YYYY-MM`) buckets,
/// summing `daily_cashflow` and `daily_change` across the bucket while taking the bucket-end
/// `invested_amount`, `current_value`, `profit_loss`, and `xirr`.
fn downsample_series(
    daily: &[crate::models::analytics::PortfolioHistoryPoint],
    weekly: bool,
) -> Vec<crate::models::analytics::PortfolioHistoryPoint> {
    use chrono::Datelike;

    let mut out: Vec<crate::models::analytics::PortfolioHistoryPoint> = Vec::new();
    let mut current_bucket: Option<(i32, u32)> = None;

    for pt in daily {
        let Ok(d) = NaiveDate::parse_from_str(&pt.date, "%Y-%m-%d") else {
            continue;
        };
        let bucket = if weekly {
            let iso = d.iso_week();
            (iso.year(), iso.week())
        } else {
            (d.year(), d.month())
        };

        if current_bucket == Some(bucket) {
            if let Some(last) = out.last_mut() {
                let prev_cf = last.daily_cashflow;
                let prev_chg = last.daily_change;
                *last = pt.clone();
                last.daily_cashflow = round2(prev_cf + pt.daily_cashflow);
                last.daily_change = round2(prev_chg + pt.daily_change);
            }
        } else {
            current_bucket = Some(bucket);
            out.push(pt.clone());
        }
    }

    out
}

/// Warm-started Newton-Raphson XIRR solver for fast daily time-series generation.
fn solve_warm_xirr(
    cashflows: &[(f64, f64)],
    terminal_day: f64,
    terminal_value: f64,
    initial_guess: f64,
) -> Option<f64> {
    let mut guesses = [initial_guess, 0.12, 0.0, -0.15, 0.30];

    for g in &mut guesses {
        let mut rate = g.clamp(-0.95, 10.0);
        for _ in 0..35 {
            let base = 1.0 + rate;
            if base <= 1e-6 {
                break;
            }

            let mut npv = terminal_value * base.powf(-terminal_day / 365.0);
            let mut d_npv =
                (-terminal_day / 365.0) * terminal_value * base.powf((-terminal_day / 365.0) - 1.0);

            for &(t_days, cf) in cashflows {
                let exp = -t_days / 365.0;
                let disc = base.powf(exp);
                npv += cf * disc;
                d_npv += exp * cf * base.powf(exp - 1.0);
            }

            if npv.abs() < 1e-4 {
                return if rate.is_finite() { Some(rate) } else { None };
            }
            if d_npv.abs() < 1e-12 {
                break;
            }

            let next_rate = rate - (npv / d_npv);
            if !next_rate.is_finite() || next_rate <= -0.999 || next_rate > 50.0 {
                break;
            }
            if (next_rate - rate).abs() < 1e-7 {
                return Some(next_rate);
            }
            rate = next_rate;
        }
    }

    None
}

// 1. Indian Financial Year mapping (`indian_financial_year`) & calendar month boundary math (`add_calendar_months`, leap years).
// 2. Indian Income Tax STCG vs. LTCG classification rules across Equity (Sec 112A / 111A), Debt (pre-Apr 2023 vs Sec 50AA), and Hybrid funds.
// 3. Multi-tranche FIFO lot matching, partial lot redemptions, proportional STT allocation, and Financial Year filtering.
// 4. Tax-harvesting FIFO boundary protection (guaranteeing STCG tranches are never touched even if a newer tranche is profitable).
// 5. Tax-harvesting exemption headroom deduction (subtracting already-realised current-FY Equity LTCG) and partial-lot unit sizing up to ₹1.25L or custom ₹10L limits.
// 6. Active vs. Exited holdings FIFO cost basis, unrealised vs. realised gains, 1-day delta, and XIRR.

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tx(
        folio: &str,
        isin: &str,
        code: Option<i64>,
        fund_name: &str,
        category: &str,
        date: &str,
        tx_type: &str,
        units: f64,
        nav: f64,
        gross: f64,
        stamp: f64,
        stt: f64,
        net: f64,
    ) -> PortfolioTxRow {
        PortfolioTxRow {
            folio_no: folio.to_string(),
            isin: isin.to_string(),
            scheme_code: code,
            fund_name: fund_name.to_string(),
            category: category.to_string(),
            tx_date: date.to_string(),
            tx_type: tx_type.to_string(),
            description: String::new(),
            units,
            nav,
            gross_amount: gross,
            stamp_duty: stamp,
            stt,
            net_amount: net,
        }
    }

    #[test]
    fn test_indian_financial_year_boundaries() {
        assert_eq!(
            indian_financial_year(NaiveDate::from_ymd_opt(2025, 3, 31).unwrap()),
            "2024-25"
        );
        assert_eq!(
            indian_financial_year(NaiveDate::from_ymd_opt(2025, 4, 1).unwrap()),
            "2025-26"
        );
        assert_eq!(
            indian_financial_year(NaiveDate::from_ymd_opt(2026, 12, 20).unwrap()),
            "2026-27"
        );
    }

    #[test]
    fn test_calendar_months_and_leap_year_clamping() {
        // Leap day + 12 months clamps to Feb 28
        let leap = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(
            add_calendar_months(leap, 12),
            NaiveDate::from_ymd_opt(2025, 2, 28).unwrap()
        );

        // Jan 31 + 1 month clamps to Feb 28 (non-leap)
        let jan31 = NaiveDate::from_ymd_opt(2025, 1, 31).unwrap();
        assert_eq!(
            add_calendar_months(jan31, 1),
            NaiveDate::from_ymd_opt(2025, 2, 28).unwrap()
        );
    }

    #[test]
    fn test_indian_tax_classification_equity_debt_hybrid() {
        // 1. Equity: Exactly 12 months is STCG; 12 months + 1 day is LTCG
        let eq_buy = NaiveDate::from_ymd_opt(2025, 1, 10).unwrap();
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Equity,
                eq_buy,
                NaiveDate::from_ymd_opt(2026, 1, 10).unwrap()
            )
            .0,
            GainTerm::STCG
        );
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Equity,
                eq_buy,
                NaiveDate::from_ymd_opt(2026, 1, 11).unwrap()
            )
            .0,
            GainTerm::LTCG
        );

        // 2. Debt acquired >= 01-Apr-2023 (Sec 50AA): Always STCG even after 2+ years
        let debt_new_buy = NaiveDate::from_ymd_opt(2023, 4, 1).unwrap();
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Debt,
                debt_new_buy,
                NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()
            )
            .0,
            GainTerm::STCG
        );

        // 3. Debt acquired < 01-Apr-2023 and sold >= 23-Jul-2024: > 24 months is LTCG
        let debt_old_buy = NaiveDate::from_ymd_opt(2023, 3, 15).unwrap();
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Debt,
                debt_old_buy,
                NaiveDate::from_ymd_opt(2025, 3, 15).unwrap()
            )
            .0,
            GainTerm::STCG
        );
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Debt,
                debt_old_buy,
                NaiveDate::from_ymd_opt(2025, 3, 16).unwrap()
            )
            .0,
            GainTerm::LTCG
        );

        // 4. Hybrid sold post-Jul 2024: <= 24 months STCG, > 24 months LTCG
        let hyb_buy = NaiveDate::from_ymd_opt(2024, 5, 1).unwrap();
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Hybrid,
                hyb_buy,
                NaiveDate::from_ymd_opt(2026, 5, 1).unwrap()
            )
            .0,
            GainTerm::STCG
        );
        assert_eq!(
            classify_indian_capital_gain(
                &Category::Hybrid,
                hyb_buy,
                NaiveDate::from_ymd_opt(2026, 5, 2).unwrap()
            )
            .0,
            GainTerm::LTCG
        );
    }

    #[test]
    fn test_fifo_capital_gains_multi_lot_split_stt_and_fy_filter() {
        let nav_by_code = HashMap::new();
        let nav_by_isin = HashMap::new();

        // Scenario:
        // Lot 1: 2024-02-01, Buy 100 units @ 100.00 -> Gross = 10,000.00 (Stamp duty 0.50 included)
        // Lot 2: 2025-02-01, Buy 100 units @ 120.00 -> Gross = 12,000.00
        // Sale : 2025-06-15 (FY 2025-26), Sell 150 units @ 150.00 -> Gross = 22,500.00, STT = 0.22, Net = 22,499.78
        //   -> Matches Lot 1 (100 units, held > 12m -> LTCG):
        //      Proceeds share = 22,499.78 * (100/150) = 14,999.8533..., Cost = 10,000.00 -> LTCG = 4,999.85
        //   -> Matches Lot 2 (50 units, held ~4.5m -> STCG):
        //      Proceeds share = 22,499.78 * (50/150)  = 7,499.9266...,  Cost = 6,000.00  -> STCG = 1,499.93
        let txs = vec![
            make_tx(
                "111/22",
                "INF179K01XQ0",
                Some(118989),
                "HDFC Mid Cap Fund",
                "Equity",
                "2024-02-01",
                "Purchase",
                100.0,
                100.0,
                10000.0,
                0.50,
                0.0,
                9999.50,
            ),
            make_tx(
                "111/22",
                "INF179K01XQ0",
                Some(118989),
                "HDFC Mid Cap Fund",
                "Equity",
                "2025-02-01",
                "Purchase",
                100.0,
                120.0,
                12000.0,
                0.60,
                0.0,
                11999.40,
            ),
            make_tx(
                "111/22",
                "INF179K01XQ0",
                Some(118989),
                "HDFC Mid Cap Fund",
                "Equity",
                "2025-06-15",
                "Redemption",
                -150.0,
                150.0,
                -22500.0,
                0.0,
                0.22,
                -22499.78,
            ),
        ];

        // Query with FY 2025-26 filter
        let res =
            calculate_capital_gains(&txs, &nav_by_code, &nav_by_isin, Some("FY 2025-26"), None);
        assert_eq!(res.financial_year_filter.as_deref(), Some("2025-26"));
        assert_eq!(res.lots.len(), 2);

        assert_eq!(res.lots[0].gain_term, GainTerm::LTCG);
        assert!((res.lots[0].units_sold - 100.0).abs() < 1e-4);
        assert!((res.lots[0].capital_gain - 4999.85).abs() < 1e-2);

        assert_eq!(res.lots[1].gain_term, GainTerm::STCG);
        assert!((res.lots[1].units_sold - 50.0).abs() < 1e-4);
        assert!((res.lots[1].capital_gain - 1499.93).abs() < 1e-2);

        assert!((res.summary.equity_ltcg - 4999.85).abs() < 1e-2);
        assert!((res.summary.equity_stcg - 1499.93).abs() < 1e-2);
        assert!((res.summary.total_stt_paid - 0.22).abs() < 1e-2);

        // Query a different FY with no sales -> empty lots, zero summary
        let empty_fy =
            calculate_capital_gains(&txs, &nav_by_code, &nav_by_isin, Some("2024-25"), None);
        assert!(empty_fy.lots.is_empty());
        assert_eq!(empty_fy.summary.total_capital_gain, 0.0);
    }

    #[test]
    fn test_tax_harvesting_fifo_safeguard_and_headroom_capping() {
        let today = chrono::Local::now().date_naive();
        let current_fy = indian_financial_year(today);

        // Relative dates anchored to `today` so test stays deterministic forever:
        // - Old LTCG lot (> 2 years ago)
        // - Recent STCG lot (3 months ago)
        // - Current FY sale date (today)
        let old_date = (today - chrono::Duration::days(800))
            .format("%Y-%m-%d")
            .to_string();
        let recent_date = (today - chrono::Duration::days(90))
            .format("%Y-%m-%d")
            .to_string();
        let today_str = today.format("%Y-%m-%d").to_string();

        let mut nav_by_code = HashMap::new();
        // Fund A latest NAV = 200.00
        nav_by_code.insert(
            100001,
            NavSnapshot {
                latest_nav: 200.0,
                prev_nav: 198.0,
            },
        );
        // Fund B latest NAV = 250.00
        nav_by_code.insert(
            100002,
            NavSnapshot {
                latest_nav: 250.0,
                prev_nav: 249.0,
            },
        );
        let nav_by_isin = HashMap::new();

        let txs = vec![
            // Fund A:
            // 1. Bought 1,250 units > 2 years ago @ 100.00 (cost = 1,25,000)
            make_tx(
                "FOLIO_A",
                "INF000000001",
                Some(100001),
                "Alpha Equity Fund",
                "Equity",
                &old_date,
                "Purchase",
                1250.0,
                100.0,
                125000.0,
                0.0,
                0.0,
                125000.0,
            ),
            // 2. Sold 250 units TODAY @ 200.00 -> Realises ₹25,000 Equity LTCG in `current_fy`!
            //    Leaves 1,000 LTCG units in Fund A (unrealised gain = 1,000 * (200 - 100) = ₹1,00,000)
            make_tx(
                "FOLIO_A",
                "INF000000001",
                Some(100001),
                "Alpha Equity Fund",
                "Equity",
                &today_str,
                "Redemption",
                -250.0,
                200.0,
                -50000.0,
                0.0,
                0.0,
                -50000.0,
            ),
            // 3. Also bought 500 STCG units 90 days ago @ 150.00 (gain = ₹25,000, but STCG!)
            make_tx(
                "FOLIO_A",
                "INF000000001",
                Some(100001),
                "Alpha Equity Fund",
                "Equity",
                &recent_date,
                "SIP",
                500.0,
                150.0,
                75000.0,
                0.0,
                0.0,
                75000.0,
            ),
            // Fund B:
            // 4. Bought 1,000 LTCG units > 2 years ago @ 100.00 (unrealised LTCG = ₹1,50,000)
            make_tx(
                "FOLIO_B",
                "INF000000002",
                Some(100002),
                "Beta Flexi Cap Fund",
                "Equity",
                &old_date,
                "Purchase",
                1000.0,
                100.0,
                100000.0,
                0.0,
                0.0,
                100000.0,
            ),
        ];

        // Case 1: Default statutory ₹1,25,000 limit
        // - Already realised LTCG this FY = ₹25,000 -> Remaining headroom = ₹1,00,000
        // - Total eligible unrealised LTCG = ₹1,00,000 (Fund A) + ₹1,50,000 (Fund B) = ₹2,50,000
        //   (Note: Fund A's 500 STCG units are EXCLUDED!)
        let res = calculate_capital_gains(&txs, &nav_by_code, &nav_by_isin, None, None);
        let th = &res.tax_harvesting;

        assert_eq!(th.current_fy, current_fy);
        assert_eq!(th.annual_ltcg_exemption_limit, 125000.0);
        assert!((th.already_realised_equity_ltcg_this_fy - 25000.0).abs() < 1e-2);
        assert!((th.remaining_exemption_headroom - 100000.0).abs() < 1e-2);
        assert!((th.total_eligible_unrealised_ltcg - 250000.0).abs() < 1e-2);
        assert!((th.recommended_harvest_gain - 100000.0).abs() < 1e-2);
        assert!((th.unused_headroom_after_harvest - 0.0).abs() < 1e-2);

        // Verify none of the candidates ever include the 90-day STCG lot
        for c in &th.candidates {
            assert!(
                c.holding_days > 365,
                "STCG lot leaked into harvest candidates!"
            );
        }

        // Case 2: Custom ₹2,00,000 limit -> Remaining headroom = ₹1,75,000
        // Should take all 1,000 LTCG units of Fund A (₹1,00,000 gain) + partial 500 units of Fund B (₹75,000 gain)
        let res_custom =
            calculate_capital_gains(&txs, &nav_by_code, &nav_by_isin, None, Some(200_000.0));
        let th2 = &res_custom.tax_harvesting;

        assert!((th2.remaining_exemption_headroom - 175000.0).abs() < 1e-2);
        assert!((th2.recommended_harvest_gain - 175000.0).abs() < 1e-2);
        assert_eq!(th2.candidates.len(), 2);

        let cand_a = th2
            .candidates
            .iter()
            .find(|c| c.folio == "FOLIO_A")
            .unwrap();
        assert!(!cand_a.is_partial_lot);
        assert!((cand_a.suggested_redeem_units - 1000.0).abs() < 1e-4);

        let cand_b = th2
            .candidates
            .iter()
            .find(|c| c.folio == "FOLIO_B")
            .unwrap();
        assert!(cand_b.is_partial_lot);
        assert!((cand_b.suggested_redeem_units - 500.0).abs() < 1e-4);
        assert!((cand_b.estimated_ltcg_harvested - 75000.0).abs() < 1e-2);
    }

    #[test]
    fn test_dashboard_active_and_exited_holdings_with_fifo() {
        let mut nav_by_code = HashMap::new();
        nav_by_code.insert(
            122639,
            NavSnapshot {
                latest_nav: 120.00,
                prev_nav: 118.00,
            },
        );
        let nav_by_isin = HashMap::new();

        let txs = vec![
            make_tx(
                "10293847/56",
                "INF879O01027",
                Some(122639),
                "Parag Parikh Flexi Cap Fund",
                "Equity",
                "2024-01-01",
                "Purchase",
                100.0,
                100.0,
                10000.0,
                0.0,
                0.0,
                10000.0,
            ),
            make_tx(
                "10293847/56",
                "INF879O01027",
                Some(122639),
                "Parag Parikh Flexi Cap Fund",
                "Equity",
                "2024-06-01",
                "Purchase",
                100.0,
                110.0,
                11000.0,
                0.0,
                0.0,
                11000.0,
            ),
            make_tx(
                "10293847/56",
                "INF879O01027",
                Some(122639),
                "Parag Parikh Flexi Cap Fund",
                "Equity",
                "2025-01-01",
                "Redemption",
                -150.0,
                115.0,
                -17250.0,
                0.0,
                0.17,
                -17249.83,
            ),
            make_tx(
                "99887766/01",
                "INF179KB1HK0",
                Some(118989),
                "HDFC Liquid Fund",
                "Debt",
                "2024-01-01",
                "Purchase",
                100.0,
                50.0,
                5000.0,
                0.0,
                0.0,
                5000.0,
            ),
            make_tx(
                "99887766/01",
                "INF179KB1HK0",
                Some(118989),
                "HDFC Liquid Fund",
                "Debt",
                "2025-01-01",
                "Redemption",
                -100.0,
                55.0,
                -5500.0,
                0.0,
                0.0,
                -5500.0,
            ),
        ];

        let resp = calculate_dashboard(&txs, &nav_by_code, &nav_by_isin);

        assert_eq!(resp.funds.len(), 1);
        let active = &resp.funds[0];
        assert!(active.is_active);
        assert!((active.active_units - 50.0).abs() < 1e-4);
        assert!((active.amount_invested - 5500.0).abs() < 1e-2);
        assert!((active.unrealised_gain - 500.0).abs() < 1e-2);
        assert!((active.realised_gain - 1749.83).abs() < 1e-2);
        assert!((active.absolute_gain - 2249.83).abs() < 1e-2);

        assert_eq!(resp.exited_funds.len(), 1);
        let exited = &resp.exited_funds[0];
        assert!(!exited.is_active);
        assert!((exited.realised_gain - 500.0).abs() < 1e-2);
        assert!((resp.overall_realised_gain - 2249.83).abs() < 1e-2);
        assert!((resp.overall_gain - 2749.83).abs() < 1e-2);
    }

    #[test]
    fn test_failed_sip_reversal_and_portfolio_history_series() {
        let mut nav_by_code = HashMap::new();
        nav_by_code.insert(122639, NavSnapshot { latest_nav: 110.0, prev_nav: 108.0 });

        let mut rev_tx = make_tx("101/01", "INF879O01027", Some(122639), "PPFAS Flexi Cap", "Equity", "2026-01-12", "Redemption", -50.0, 100.0, -5000.0, 0.0, 0.0, -5000.0);
        rev_tx.description = "ECS Return - Payment not received".to_string();

        let txs = vec![
            make_tx("101/01", "INF879O01027", Some(122639), "PPFAS Flexi Cap", "Equity", "2026-01-10", "SIP", 50.0, 100.0, 5000.0, 0.0, 0.0, 5000.0),
            rev_tx,
            make_tx("101/01", "INF879O01027", Some(122639), "PPFAS Flexi Cap", "Equity", "2026-02-10", "SIP", 100.0, 100.0, 10000.0, 0.0, 0.0, 10000.0),
        ];

        let dash = calculate_dashboard(&txs, &nav_by_code, &HashMap::new());
        assert!((dash.overall_invested - 10000.0).abs() < 1e-2);
        assert!((dash.overall_realised_gain - 0.0).abs() < 1e-2);

        let mut hists = HashMap::new();
        let mut h = std::collections::BTreeMap::new();
        h.insert(NaiveDate::from_ymd_opt(2026, 2, 10).unwrap(), 100.0);
        h.insert(NaiveDate::from_ymd_opt(2026, 2, 20).unwrap(), 110.0);
        hists.insert("INF879O01027".to_string(), h);

        let hist_resp = calculate_portfolio_history(&txs, &hists, &crate::models::analytics::PortfolioHistoryParams {
            from: Some("2026-02-10".into()), to: Some("2026-02-20".into()), interval: Some("weekly".into()), ..Default::default()
        }).unwrap();
        assert_eq!(hist_resp.applied_interval, "weekly");
        assert!((hist_resp.summary.ending_value - 11000.0).abs() < 1e-2);
    }
}
