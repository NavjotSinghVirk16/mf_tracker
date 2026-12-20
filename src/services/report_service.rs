use std::collections::{HashMap, VecDeque};

use chrono::NaiveDate;
use rusqlite::Connection;
use xirr::{Payment, compute};

use crate::models::analytics::{Category, DashboardResponse, FundSummary};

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
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
}

/// Latest and previous trading-day NAVs resolved from `amfi_nav.db`.
#[derive(Debug, Clone, Copy)]
pub struct NavSnapshot {
    pub latest_nav: f64,
    pub prev_nav: f64,
}

/// Single purchase tranche tracked in a per-folio FIFO queue.
#[derive(Debug, Clone, Copy)]
struct FifoLot {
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
                t.units,
                t.nav,
                t.gross_amount,
                t.stamp_duty,
                t.stt,
                t.net_amount
            FROM transactions t
            JOIN folios f ON f.id = t.folio_id
            ORDER BY t.tx_date ASC, t.id ASC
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
                units: r.get(7)?,
                nav: r.get(8)?,
                gross_amount: r.get(9)?,
                stamp_duty: r.get(10)?,
                stt: r.get(11)?,
                net_amount: r.get(12)?,
            })
        })
        .map_err(|e| format!("Failed querying portfolio transactions: {}", e))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("Row read error: {}", e))?);
    }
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

    // Group transactions chronologically by (folio_no, isin)
    let mut holdings_map: HashMap<(String, String), HoldingAcc> = HashMap::new();
    let mut overall_cashflows: Vec<Payment> = Vec::new();
    let mut latest_valuation_date: Option<NaiveDate> = None;

    for tx in transactions {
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

        // FIFO Lot Accounting + Cashflow Sign Convention
        let signed_cashflow = if tx.units > 0.0 {
            let gross_cost = tx.gross_amount.abs();
            entry.fifo_lots.push_back(FifoLot {
                units: tx.units,
                cost: gross_cost,
            });
            -gross_cost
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
            entry.total_cost_sold += cost_sold;
            entry.realised_gain += net_proceeds - cost_sold;
            net_proceeds
        } else if tx.tx_type.eq_ignore_ascii_case("DIVIDEND") {
            let div_inflow = tx.net_amount.abs();
            entry.realised_gain += div_inflow;
            div_inflow
        } else {
            -tx.gross_amount.abs()
        };

        if let Ok(parsed_date) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") {
            if signed_cashflow.abs() > f64::EPSILON {
                let p = Payment {
                    date: parsed_date,
                    amount: signed_cashflow,
                };
                entry.cashflows.push(p);
                overall_cashflows.push(p);
            }

            if latest_valuation_date.map_or(true, |d| parsed_date > d) {
                latest_valuation_date = Some(parsed_date);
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

            // Terminal valuation cashflow (positive inflow today) for active holding XIRR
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
            // Fully exited holding: no terminal valuation cashflow needed since remaining value is 0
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

    // Sort active funds by largest current value first
    active_funds.sort_by(|a, b| {
        b.current_value
            .partial_cmp(&a.current_value)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // Sort exited funds by largest realised gain first
    exited_funds.sort_by(|a, b| {
        b.realised_gain
            .partial_cmp(&a.realised_gain)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // Second pass: compute each active fund's 1-day gain as % of total portfolio value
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fifo_active_and_exited_funds() {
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
            // Active fund: Buy 200 units across 2 lots, sell 150 units -> 50 active units left
            PortfolioTxRow {
                folio_no: "10293847/56".to_string(),
                isin: "INF879O01027".to_string(),
                scheme_code: Some(122639),
                fund_name: "Parag Parikh Flexi Cap Fund".to_string(),
                category: "Equity".to_string(),
                tx_date: "2024-01-01".to_string(),
                tx_type: "Purchase".to_string(),
                units: 100.0,
                nav: 100.0,
                gross_amount: 10000.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: 10000.0,
            },
            PortfolioTxRow {
                folio_no: "10293847/56".to_string(),
                isin: "INF879O01027".to_string(),
                scheme_code: Some(122639),
                fund_name: "Parag Parikh Flexi Cap Fund".to_string(),
                category: "Equity".to_string(),
                tx_date: "2024-06-01".to_string(),
                tx_type: "Purchase".to_string(),
                units: 100.0,
                nav: 110.0,
                gross_amount: 11000.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: 11000.0,
            },
            PortfolioTxRow {
                folio_no: "10293847/56".to_string(),
                isin: "INF879O01027".to_string(),
                scheme_code: Some(122639),
                fund_name: "Parag Parikh Flexi Cap Fund".to_string(),
                category: "Equity".to_string(),
                tx_date: "2025-01-01".to_string(),
                tx_type: "Redemption".to_string(),
                units: -150.0,
                nav: 115.0,
                gross_amount: -17250.0,
                stamp_duty: 0.0,
                stt: 0.17,
                net_amount: -17249.83,
            },
            // Exited fund: Buy 100 units @ 50 (5,000), sell all 100 units @ 55 (5,500) -> 0 units left
            PortfolioTxRow {
                folio_no: "99887766/01".to_string(),
                isin: "INF179KB1HK0".to_string(),
                scheme_code: Some(118989),
                fund_name: "HDFC Liquid Fund".to_string(),
                category: "Debt".to_string(),
                tx_date: "2024-01-01".to_string(),
                tx_type: "Purchase".to_string(),
                units: 100.0,
                nav: 50.0,
                gross_amount: 5000.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: 5000.0,
            },
            PortfolioTxRow {
                folio_no: "99887766/01".to_string(),
                isin: "INF179KB1HK0".to_string(),
                scheme_code: Some(118989),
                fund_name: "HDFC Liquid Fund".to_string(),
                category: "Debt".to_string(),
                tx_date: "2025-01-01".to_string(),
                tx_type: "Redemption".to_string(),
                units: -100.0,
                nav: 55.0,
                gross_amount: -5500.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: -5500.0,
            },
        ];

        let resp = calculate_dashboard(&txs, &nav_by_code, &nav_by_isin);

        // Active fund checks
        assert_eq!(resp.funds.len(), 1);
        let active = &resp.funds[0];
        assert!(active.is_active);
        assert!((active.active_units - 50.0).abs() < 1e-4);
        assert!((active.amount_invested - 5500.0).abs() < 1e-2);
        assert!((active.unrealised_gain - 500.0).abs() < 1e-2);
        assert!((active.realised_gain - 1749.83).abs() < 1e-2);
        assert!((active.absolute_gain - 2249.83).abs() < 1e-2);

        // Exited fund checks
        assert_eq!(resp.exited_funds.len(), 1);
        let exited = &resp.exited_funds[0];
        assert!(!exited.is_active);
        assert_eq!(exited.active_units, 0.0);
        assert_eq!(exited.amount_invested, 0.0);
        assert_eq!(exited.current_value, 0.0);
        assert_eq!(exited.unrealised_gain, 0.0);
        assert!((exited.realised_gain - 500.0).abs() < 1e-2);
        assert!((exited.absolute_gain - 500.0).abs() < 1e-2);
        assert!((exited.absolute_gain_pct - 10.0).abs() < 1e-2);
        assert!(exited.xirr > 9.9 && exited.xirr < 10.1);

        // Overall portfolio totals include both active and exited realised gains
        assert!((resp.overall_realised_gain - 2249.83).abs() < 1e-2);
        assert!((resp.overall_gain - 2749.83).abs() < 1e-2);
    }
}
