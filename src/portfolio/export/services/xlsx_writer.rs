use super::ledger_grid::{FundKey, LedgerGrid, build_ledger_grid};
use super::xlsx_formats::{SheetFormats, col_idx_to_excel_letters};
use crate::portfolio::analytics::{PortfolioTxRow, solve_warm_xirr};
use crate::utils::{round2, round4};
use chrono::NaiveDate;
use rust_xlsxwriter::{Formula, Workbook};
use std::collections::{BTreeMap, HashMap};
use tracing::{debug, debug_span, info};

/// Generates an `.xlsx` workbook buffer replicating the daily multi-fund ledger
/// with 3-tier merged headers, forward-filled daily NAVs, live Excel formulas,
/// Indian Rupee formatting, and exact daily rolling XIRR.
pub fn generate_portfolio_xlsx(
    transactions: &[PortfolioTxRow],
    nav_histories: &HashMap<String, BTreeMap<NaiveDate, f64>>,
    from_filter: Option<&str>,
    to_filter: Option<&str>,
) -> Result<Vec<u8>, String> {
    let _span = debug_span!(
        "generate_portfolio_xlsx",
        tx_count = transactions.len(),
        ?from_filter,
        ?to_filter
    )
    .entered();
    let LedgerGrid { funds, tx_by_fund_date, timeline, start_date, filter_from } =
        build_ledger_grid(transactions, nav_histories, from_filter, to_filter)?;
    debug!(fund_columns = funds.len(), %start_date, timeline_days = timeline.len(), "Built daily ledger grid");

    let sheet_name = crate::portfolio::config::PortfolioConfig::load().xlsx_sheet_name;
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet.set_name(&sheet_name).map_err(|e| format!("Failed setting worksheet name: {e}"))?;
    worksheet.set_freeze_panes(4, 1).map_err(|e| format!("Failed setting freeze panes: {e}"))?;
    let fmts = SheetFormats::build();
    worksheet.set_row_height(0, 20).ok();
    worksheet.set_row_height(1, 20).ok();
    worksheet.set_row_height(2, 28).ok();
    worksheet.set_row_height(3, 28).ok();

    worksheet
        .merge_range(0, 0, 3, 0, "Transaction Date", &fmts.subhdr)
        .map_err(|e| format!("Header merge failed: {}", e))?;
    worksheet.set_column_width(0, 16).ok();

    let sub_headers = ["Amount", "Units", "NAV", "Balance Units", "Cumulative Amount", "Value"];
    let sub_widths = [14.0, 12.0, 12.0, 14.0, 17.0, 16.0];

    for (idx, fund) in funds.iter().enumerate() {
        let base_col = (1 + idx * 6) as u16;
        let end_col = base_col + 5;
        worksheet.merge_range(0, base_col, 0, end_col, &fund.folio, &fmts.hdr_folio).map_err(|e| format!("Folio merge failed: {}", e))?;
        worksheet.merge_range(1, base_col, 1, end_col, &fund.isin, &fmts.hdr_isin).map_err(|e| format!("ISIN merge failed: {}", e))?;
        worksheet.merge_range(2, base_col, 2, end_col, &fund.fund_name, &fmts.hdr_fund).map_err(|e| format!("Fund name merge failed: {}", e))?;
        for (offset, title) in sub_headers.iter().enumerate() {
            let c = base_col + offset as u16;
            worksheet.write_string_with_format(3, c, *title, &fmts.subhdr).ok();
            worksheet.set_column_width(c, sub_widths[offset]).ok();
        }
    }

    // 5. Write Overall Portfolio Rollup Headers on the Right
    let summary_start_col = (1 + funds.len() * 6) as u16;
    let summary_headers = [
        ("Total Amount", 16.0),
        ("Total Cumulative Amount", 20.0),
        ("Total Value", 18.0),
        ("Profit / Loss", 17.0),
        ("Change From Previous", 18.0),
        ("Absolute Gain %", 15.0),
        ("Overall XIRR", 14.0),
        ("Remarks", 18.0),
        ("Date", 14.0),
    ];

    for (offset, (title, width)) in summary_headers.iter().enumerate() {
        let c = summary_start_col + offset as u16;
        worksheet
            .merge_range(0, c, 3, c, *title, &fmts.subhdr)
            .map_err(|e| format!("Summary header merge failed: {}", e))?;
        worksheet.set_column_width(c, *width).ok();
    }

    // 6. Simulate Daily Portfolio State & Write Rows
    struct FundRunningState {
        balance_units: f64,
        cum_cashflow: f64,
        last_known_nav: f64,
    }

    let mut running_states: Vec<FundRunningState> = funds
        .iter()
        .map(|_| FundRunningState {
            balance_units: 0.0,
            cum_cashflow: 0.0,
            last_known_nav: 0.0,
        })
        .collect();

    let fund_keys: Vec<FundKey> = funds
        .iter()
        .map(|f| FundKey {
            folio: f.folio.clone(),
            isin: f.isin.clone(),
        })
        .collect();

    let mut xirr_cashflows: Vec<(f64, f64)> = Vec::new();
    let mut warm_xirr_rate: f64 = 0.12;
    let mut prev_profit_loss: Option<f64> = None;

    let mut excel_row: u32 = 4; // 0-indexed Row 4 == Excel Row 5

    for &day in &timeline {
        let mut day_total_cashflow = 0.0;
        let mut day_total_cum_cashflow = 0.0;
        let mut day_total_value = 0.0;
        let mut active_funds_with_nav = 0usize;
        let mut active_funds_total = 0usize;

        struct CellSnapshot {
            amount: f64,
            units: f64,
            nav: f64,
            bal_units: f64,
            cum_amount: f64,
            value: f64,
        }
        let mut day_cells: Vec<CellSnapshot> = Vec::with_capacity(funds.len());

        for (i, key) in fund_keys.iter().enumerate() {
            let state = &mut running_states[i];
            let mut tx_amount = 0.0;
            let mut tx_units = 0.0;

            if let Some(fund_txs) = tx_by_fund_date.get(key)
                && let Some(agg) = fund_txs.get(&day)
            {
                tx_amount = agg.cashflow;
                tx_units = agg.units;
                state.balance_units += agg.units;
                if state.balance_units.abs() < 1e-6 {
                    state.balance_units = 0.0;
                }
                state.cum_cashflow += agg.cashflow;
                if let Some(t_nav) = agg.tx_nav {
                    state.last_known_nav = t_nav;
                }
            }

            if let Some(hist) = nav_histories.get(&key.isin)
                && let Some(&nav_val) = hist.get(&day)
            {
                state.last_known_nav = nav_val;
            }

            let val = if state.balance_units > 0.0 && state.last_known_nav > 0.0 {
                state.balance_units * state.last_known_nav
            } else {
                0.0
            };

            if state.balance_units > 0.0001 {
                active_funds_total += 1;
                if state.last_known_nav > 0.0 {
                    active_funds_with_nav += 1;
                }
            }

            day_total_cashflow += tx_amount;
            day_total_cum_cashflow += state.cum_cashflow;
            day_total_value += val;

            day_cells.push(CellSnapshot {
                amount: tx_amount,
                units: tx_units,
                nav: state.last_known_nav,
                bal_units: state.balance_units,
                cum_amount: state.cum_cashflow,
                value: val,
            });
        }

        if day_total_cashflow.abs() > 1e-6 {
            let days_offset = (day - start_date).num_days() as f64;
            xirr_cashflows.push((days_offset, day_total_cashflow));
        }

        let net_invested = -day_total_cum_cashflow;
        let profit_loss = day_total_value - net_invested;
        let change_from_prev = prev_profit_loss.map_or(0.0, |prev| profit_loss - prev);
        prev_profit_loss = Some(profit_loss);

        let abs_gain_pct = if net_invested > 1.0 {
            profit_loss / net_invested
        } else {
            0.0
        };

        let days_elapsed = (day - start_date).num_days() as f64;
        let daily_xirr =
            if day_total_value > 1.0 && days_elapsed >= 1.0 && !xirr_cashflows.is_empty() {
                if let Some(r) = solve_warm_xirr(
                    &xirr_cashflows,
                    days_elapsed,
                    day_total_value,
                    warm_xirr_rate,
                ) {
                    warm_xirr_rate = r;
                    r
                } else {
                    0.0
                }
            } else {
                0.0
            };

        if let Some(ff) = filter_from
            && day < ff
        {
            continue;
        }

        let date_str = day.format("%Y-%m-%d").to_string();
        let excel_row_1based = excel_row + 1;

        // Write Column A: Transaction Date
        worksheet
            .write_string_with_format(excel_row, 0, &date_str, &fmts.date)
            .ok();

        let mut value_cell_refs: Vec<String> = Vec::with_capacity(funds.len());
        let mut amount_cell_refs: Vec<String> = Vec::with_capacity(funds.len());
        let mut cum_cell_refs: Vec<String> = Vec::with_capacity(funds.len());

        for (i, cell) in day_cells.iter().enumerate() {
            let base_col = (1 + i * 6) as u16;
            let amt_col = base_col;
            let unit_col = base_col + 1;
            let nav_col = base_col + 2;
            let bal_col = base_col + 3;
            let cum_col = base_col + 4;
            let val_col = base_col + 5;

            worksheet
                .write_number_with_format(excel_row, amt_col, round2(cell.amount), &fmts.currency)
                .ok();
            worksheet
                .write_number_with_format(excel_row, unit_col, round4(cell.units), &fmts.units)
                .ok();
            worksheet
                .write_number_with_format(excel_row, nav_col, round4(cell.nav), &fmts.nav)
                .ok();
            worksheet
                .write_number_with_format(excel_row, bal_col, round4(cell.bal_units), &fmts.units)
                .ok();
            worksheet
                .write_number_with_format(
                    excel_row,
                    cum_col,
                    round2(cell.cum_amount),
                    &fmts.currency,
                )
                .ok();

            // Live Excel Formula for Value: =ROUND(BalUnits * NAV, 2) with cached result
            let bal_ref = format!("{}{}", col_idx_to_excel_letters(bal_col), excel_row_1based);
            let nav_ref = format!("{}{}", col_idx_to_excel_letters(nav_col), excel_row_1based);
            let val_formula = Formula::new(format!("=ROUND({}*{},2)", bal_ref, nav_ref))
                .set_result(format!("{:.2}", round2(cell.value)));
            worksheet
                .write_formula_with_format(excel_row, val_col, val_formula, &fmts.currency)
                .ok();

            amount_cell_refs.push(format!(
                "{}{}",
                col_idx_to_excel_letters(amt_col),
                excel_row_1based
            ));
            cum_cell_refs.push(format!(
                "{}{}",
                col_idx_to_excel_letters(cum_col),
                excel_row_1based
            ));
            value_cell_refs.push(format!(
                "{}{}",
                col_idx_to_excel_letters(val_col),
                excel_row_1based
            ));
        }

        // Write Summary Columns on the Right using Formula::set_result + write_formula_with_format
        let col_tot_amt = summary_start_col;
        let col_tot_cum = summary_start_col + 1;
        let col_tot_val = summary_start_col + 2;
        let col_pnl = summary_start_col + 3;
        let col_chg = summary_start_col + 4;
        let col_abs_pct = summary_start_col + 5;
        let col_xirr = summary_start_col + 6;
        let col_rem = summary_start_col + 7;
        let col_date2 = summary_start_col + 8;

        let tot_amt_formula = Formula::new(format!("=SUM({})", amount_cell_refs.join(",")))
            .set_result(format!("{:.2}", round2(day_total_cashflow)));
        let tot_cum_formula = Formula::new(format!("=SUM({})", cum_cell_refs.join(",")))
            .set_result(format!("{:.2}", round2(day_total_cum_cashflow)));
        let tot_val_formula = Formula::new(format!("=SUM({})", value_cell_refs.join(",")))
            .set_result(format!("{:.2}", round2(day_total_value)));

        let tot_cum_ref = format!(
            "{}{}",
            col_idx_to_excel_letters(col_tot_cum),
            excel_row_1based
        );
        let tot_val_ref = format!(
            "{}{}",
            col_idx_to_excel_letters(col_tot_val),
            excel_row_1based
        );
        let pnl_ref = format!("{}{}", col_idx_to_excel_letters(col_pnl), excel_row_1based);

        let pnl_formula = Formula::new(format!("={}+{}", tot_val_ref, tot_cum_ref))
            .set_result(format!("{:.2}", round2(profit_loss)));

        let chg_formula_str = if excel_row == 4 {
            "=0".to_string()
        } else {
            let prev_pnl_ref = format!(
                "{}{}",
                col_idx_to_excel_letters(col_pnl),
                excel_row_1based - 1
            );
            format!("={}-{}", pnl_ref, prev_pnl_ref)
        };
        let chg_formula =
            Formula::new(chg_formula_str).set_result(format!("{:.2}", round2(change_from_prev)));

        let abs_pct_formula = Formula::new(format!(
            "=IF(ABS({})>1,{}/ABS({}),0)",
            tot_cum_ref, pnl_ref, tot_cum_ref
        ))
        .set_result(format!("{:.6}", abs_gain_pct));

        worksheet
            .write_formula_with_format(excel_row, col_tot_amt, tot_amt_formula, &fmts.currency)
            .ok();
        worksheet
            .write_formula_with_format(excel_row, col_tot_cum, tot_cum_formula, &fmts.currency)
            .ok();
        worksheet
            .write_formula_with_format(excel_row, col_tot_val, tot_val_formula, &fmts.currency)
            .ok();

        let pnl_fmt = if profit_loss >= 0.0 {
            &fmts.gain_pos
        } else {
            &fmts.gain_neg
        };
        worksheet
            .write_formula_with_format(excel_row, col_pnl, pnl_formula, pnl_fmt)
            .ok();

        let chg_fmt = if change_from_prev >= 0.0 {
            &fmts.gain_pos
        } else {
            &fmts.gain_neg
        };
        worksheet
            .write_formula_with_format(excel_row, col_chg, chg_formula, chg_fmt)
            .ok();

        worksheet
            .write_formula_with_format(excel_row, col_abs_pct, abs_pct_formula, &fmts.pct)
            .ok();

        worksheet
            .write_number_with_format(excel_row, col_xirr, daily_xirr, &fmts.pct)
            .ok();

        let remark = if active_funds_total == 0 {
            "Exited All"
        } else if active_funds_with_nav >= active_funds_total {
            "All Fund NAV"
        } else {
            "Partial NAV"
        };
        worksheet
            .write_string_with_format(excel_row, col_rem, remark, &fmts.text)
            .ok();
        worksheet
            .write_string_with_format(excel_row, col_date2, &date_str, &fmts.date)
            .ok();

        excel_row += 1;
    }

    let buf = workbook
        .save_to_buffer()
        .map_err(|e| format!("Failed serializing XLSX workbook: {}", e))?;
    info!(
        fund_columns = funds.len(),
        data_rows = excel_row.saturating_sub(4),
        xlsx_bytes = buf.len(),
        "Generated portfolio ledger .xlsx workbook"
    );
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_portfolio_xlsx_produces_valid_workbook() {
        let txs = vec![PortfolioTxRow {
            folio_no: "12345/67".into(),
            isin: "INF879O01027".into(),
            scheme_code: Some(122639),
            fund_name: "Parag Parikh Flexi Cap".into(),
            category: "Equity".into(),
            tx_date: "2026-12-01".into(),
            tx_type: "SIP".into(),
            description: "SIP".into(),
            units: 50.0,
            nav: 100.0,
            gross_amount: 5000.0,
            stamp_duty: 0.25,
            stt: 0.0,
            net_amount: 4999.75,
            balance_units: None,
        }];
        let mut hists = HashMap::new();
        let mut navs = BTreeMap::new();
        navs.insert(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 100.0);
        navs.insert(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), 105.0);
        hists.insert("INF879O01027".to_string(), navs);

        let bytes =
            generate_portfolio_xlsx(&txs, &hists, Some("2026-12-01"), Some("2026-12-15")).unwrap();
        assert!(bytes.len() > 2000);
        assert_eq!(&bytes[0..2], b"PK");
    }
}
