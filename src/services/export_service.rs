use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, NaiveDate, Weekday};
use rusqlite::Connection;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Formula, Workbook};
use tracing::{debug, debug_span, info, trace};

use crate::services::report_service::PortfolioTxRow;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct FundKey {
    folio: String,
    isin: String,
}

#[derive(Debug, Clone)]
struct FundMeta {
    folio: String,
    isin: String,
    scheme_code: Option<i64>,
    fund_name: String,
    first_tx_date: NaiveDate,
}

#[derive(Debug, Clone, Default)]
struct DailyTxAgg {
    cashflow: f64, // Negative = outflow (purchase), Positive = inflow (redemption/dividend)
    units: f64,    // Positive = bought, Negative = sold
    tx_nav: Option<f64>,
}

/// Fetches complete daily NAV history (`nav_date -> nav`) for all schemes referenced by `txs`.
pub fn fetch_full_nav_histories(
    nav_conn: &Connection,
    txs: &[PortfolioTxRow],
) -> Result<HashMap<String, BTreeMap<NaiveDate, f64>>, String> {
    let _span = debug_span!("fetch_full_nav_histories", tx_count = txs.len()).entered();
    let mut isin_to_code: HashMap<String, i64> = HashMap::new();

    let mut isin_stmt = nav_conn
        .prepare_cached(
            "
            SELECT scheme_code
            FROM schemes
            WHERE isin_growth = ?1 OR isin_reinv = ?1
            LIMIT 1
            ",
        )
        .map_err(|e| format!("Failed preparing ISIN lookup: {}", e))?;

    for tx in txs {
        let isin = tx.isin.trim().to_uppercase();
        if isin.is_empty() || isin_to_code.contains_key(&isin) {
            continue;
        }
        let code_opt = tx
            .scheme_code
            .or_else(|| isin_stmt.query_row([&isin], |r| r.get::<_, i64>(0)).ok());
        if let Some(code) = code_opt {
            isin_to_code.insert(isin, code);
        }
    }

    let mut hist_stmt = nav_conn
        .prepare_cached(
            "
            SELECT nav_date, nav
            FROM nav_history
            WHERE scheme_code = ?1
            ORDER BY nav_date ASC
            ",
        )
        .map_err(|e| format!("Failed preparing NAV history query: {}", e))?;

    let mut result: HashMap<String, BTreeMap<NaiveDate, f64>> = HashMap::new();

    for (isin, code) in isin_to_code {
        let mut map = BTreeMap::new();
        let rows = hist_stmt
            .query_map([code], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
            })
            .map_err(|e| format!("Failed querying NAV history for {}: {}", code, e))?;

        for row in rows {
            if let Ok((date_str, nav)) = row
                && let Ok(d) = NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
                && nav > 0.0
            {
                map.insert(d, nav);
            }
        }
        trace!(%isin, scheme_code = code, nav_points = map.len(), "Loaded historical NAV series for export/chart");
        result.insert(isin, map);
    }

    debug!(schemes_loaded = result.len(), "Completed full NAV history fetch");
    Ok(result)
}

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
    if transactions.is_empty() {
        return Err("No portfolio transactions available to export".to_string());
    }

    let filter_from =
        from_filter.and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    let filter_to = to_filter.and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());

    // 1. Discover all unique (folio, isin) funds in chronological order of appearance
    let mut funds_map: BTreeMap<FundKey, FundMeta> = BTreeMap::new();
    let mut tx_by_fund_date: HashMap<FundKey, BTreeMap<NaiveDate, DailyTxAgg>> = HashMap::new();
    let mut all_tx_dates: BTreeSet<NaiveDate> = BTreeSet::new();

    let mut min_date: Option<NaiveDate> = None;
    let mut max_date: Option<NaiveDate> = None;

    for tx in transactions {
        let Ok(d) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else {
            continue;
        };

        min_date = Some(min_date.map_or(d, |m| m.min(d)));
        max_date = Some(max_date.map_or(d, |m| m.max(d)));
        all_tx_dates.insert(d);

        let isin = tx.isin.trim().to_uppercase();
        let key = FundKey {
            folio: tx.folio_no.trim().to_string(),
            isin: isin.clone(),
        };

        let meta = funds_map.entry(key.clone()).or_insert_with(|| FundMeta {
            folio: key.folio.clone(),
            isin: key.isin.clone(),
            scheme_code: tx.scheme_code,
            fund_name: tx.fund_name.trim().to_string(),
            first_tx_date: d,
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

        // Cashflow sign: purchase = negative outflow, redemption/dividend = positive inflow
        let d_low = tx.description.to_ascii_lowercase();
        let has_kw = tx.tx_type.trim().eq_ignore_ascii_case("REVERSAL")
            || d_low.contains("reversal")
            || d_low.contains("reversed")
            || d_low.contains("bounced")
            || d_low.contains("dishonour")
            || d_low.contains("rejected")
            || d_low.contains("credit not received")
            || d_low.contains("payment not received")
            || d_low.contains("not realised")
            || d_low.contains("not realized")
            || d_low.contains("insufficient fund")
            || d_low.contains("ecs return")
            || d_low.contains("nach return");

        let is_rev = has_kw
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

        // Cashflow sign: purchase = negative outflow, redemption/dividend = positive inflow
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

        let agg = tx_by_fund_date
            .entry(key)
            .or_default()
            .entry(d)
            .or_default();
        agg.cashflow += cf;
        agg.units += tx.units;
        if tx.nav > 0.0 {
            agg.tx_nav = Some(tx.nav);
        }
    }

    let Some(start_date) = min_date else {
        return Err("No valid transaction dates found".to_string());
    };

    let today = chrono::Local::now().date_naive();
    let mut end_date = max_date.unwrap_or(today).max(today);
    if let Some(ft) = filter_to {
        end_date = end_date.min(ft);
    }

    let mut funds: Vec<FundMeta> = funds_map.into_values().collect();
    funds.sort_by(|a, b| {
        a.first_tx_date
            .cmp(&b.first_tx_date)
            .then_with(|| a.fund_name.cmp(&b.fund_name))
            .then_with(|| a.folio.cmp(&b.folio))
    });

    let mut nav_dates_union: BTreeSet<NaiveDate> = BTreeSet::new();
    for hist in nav_histories.values() {
        for &d in hist.keys() {
            if d >= start_date && d <= end_date {
                nav_dates_union.insert(d);
            }
        }
    }

    let mut timeline: Vec<NaiveDate> = Vec::new();
    let mut cursor = start_date;
    while cursor <= end_date {
        let is_weekday = !matches!(cursor.weekday(), Weekday::Sat | Weekday::Sun);
        if is_weekday || all_tx_dates.contains(&cursor) || nav_dates_union.contains(&cursor) {
            timeline.push(cursor);
        }
        cursor += chrono::Duration::days(1);
    }
    debug!(
        fund_columns = funds.len(),
        %start_date,
        %end_date,
        timeline_days = timeline.len(),
        "Built daily multi-fund ledger grid for XLSX export"
    );

    // 2. Initialize Excel Workbook & Formats
    let mut workbook = Workbook::new();
    let worksheet = workbook.add_worksheet();
    worksheet
        .set_name("Portfolio Ledger")
        .map_err(|e| format!("Failed setting worksheet name: {}", e))?;

    worksheet
        .set_freeze_panes(4, 1)
        .map_err(|e| format!("Failed setting freeze panes: {}", e))?;

    let bg_dark = Color::RGB(0x16181D);
    let bg_header = Color::RGB(0x232730);
    let bg_subheader = Color::RGB(0x2C313C);
    let border_gray = Color::RGB(0x3E4451);
    let text_light = Color::RGB(0xE6E9EF);
    let text_muted = Color::RGB(0xA6ACCD);
    let text_green = Color::RGB(0x4ADE80);
    let text_red = Color::RGB(0xF87171);

    let fmt_hdr_folio = Format::new()
        .set_bold()
        .set_font_size(10)
        .set_font_color(text_muted)
        .set_background_color(bg_header)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_hdr_isin = Format::new()
        .set_bold()
        .set_font_size(10)
        .set_font_color(text_light)
        .set_background_color(bg_header)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_hdr_fund = Format::new()
        .set_bold()
        .set_font_size(11)
        .set_font_color(Color::White)
        .set_background_color(bg_subheader)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_subhdr = Format::new()
        .set_bold()
        .set_font_size(10)
        .set_font_color(Color::White)
        .set_background_color(bg_subheader)
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_date = Format::new()
        .set_font_size(10)
        .set_font_color(text_light)
        .set_background_color(bg_dark)
        .set_align(FormatAlign::Center)
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_currency = Format::new()
        .set_font_size(10)
        .set_font_color(text_light)
        .set_background_color(bg_dark)
        .set_num_format("#,##,##0.00;(#,##,##0.00);\"-\"")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_units = Format::new()
        .set_font_size(10)
        .set_font_color(text_light)
        .set_background_color(bg_dark)
        .set_num_format("#,##0.000;(#,##0.000);\"-\"")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_nav = Format::new()
        .set_font_size(10)
        .set_font_color(text_muted)
        .set_background_color(bg_dark)
        .set_num_format("#,##0.0000;(#,##0.0000);\"-\"")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_gain_pos = Format::new()
        .set_font_size(10)
        .set_font_color(text_green)
        .set_background_color(bg_dark)
        .set_num_format("#,##,##0.00;(#,##,##0.00);\"-\"")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_gain_neg = Format::new()
        .set_font_size(10)
        .set_font_color(text_red)
        .set_background_color(bg_dark)
        .set_num_format("#,##,##0.00;(#,##,##0.00);\"-\"")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_pct = Format::new()
        .set_font_size(10)
        .set_font_color(text_light)
        .set_background_color(bg_dark)
        .set_num_format("0.0%")
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    let fmt_text = Format::new()
        .set_font_size(10)
        .set_font_color(text_muted)
        .set_background_color(bg_dark)
        .set_align(FormatAlign::Center)
        .set_border(FormatBorder::Thin)
        .set_border_color(border_gray);

    worksheet.set_row_height(0, 20).ok();
    worksheet.set_row_height(1, 20).ok();
    worksheet.set_row_height(2, 28).ok();
    worksheet.set_row_height(3, 28).ok();

    // 3. Write Column A Header ("Transaction Date")
    worksheet
        .merge_range(0, 0, 3, 0, "Transaction Date", &fmt_subhdr)
        .map_err(|e| format!("Header merge failed: {}", e))?;
    worksheet.set_column_width(0, 16).ok();

    // 4. Write Per-Fund 6-Column Group Headers (Rows 1..4)
    let sub_headers = [
        "Amount",
        "Units",
        "NAV",
        "Balance Units",
        "Cumulative Amount",
        "Value",
    ];
    let sub_widths = [14.0, 12.0, 12.0, 14.0, 17.0, 16.0];

    for (idx, fund) in funds.iter().enumerate() {
        let base_col = (1 + idx * 6) as u16;
        let end_col = base_col + 5;

        worksheet
            .merge_range(0, base_col, 0, end_col, &fund.folio, &fmt_hdr_folio)
            .map_err(|e| format!("Folio merge failed: {}", e))?;
        worksheet
            .merge_range(1, base_col, 1, end_col, &fund.isin, &fmt_hdr_isin)
            .map_err(|e| format!("ISIN merge failed: {}", e))?;
        worksheet
            .merge_range(2, base_col, 2, end_col, &fund.fund_name, &fmt_hdr_fund)
            .map_err(|e| format!("Fund name merge failed: {}", e))?;

        for (offset, title) in sub_headers.iter().enumerate() {
            let c = base_col + offset as u16;
            worksheet
                .write_string_with_format(3, c, *title, &fmt_subhdr)
                .ok();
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
            .merge_range(0, c, 3, c, *title, &fmt_subhdr)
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
                if let Some(r) = solve_fast_xirr(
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
            .write_string_with_format(excel_row, 0, &date_str, &fmt_date)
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
                .write_number_with_format(excel_row, amt_col, round2(cell.amount), &fmt_currency)
                .ok();
            worksheet
                .write_number_with_format(excel_row, unit_col, round4(cell.units), &fmt_units)
                .ok();
            worksheet
                .write_number_with_format(excel_row, nav_col, round4(cell.nav), &fmt_nav)
                .ok();
            worksheet
                .write_number_with_format(excel_row, bal_col, round4(cell.bal_units), &fmt_units)
                .ok();
            worksheet
                .write_number_with_format(
                    excel_row,
                    cum_col,
                    round2(cell.cum_amount),
                    &fmt_currency,
                )
                .ok();

            // Live Excel Formula for Value: =ROUND(BalUnits * NAV, 2) with cached result
            let bal_ref = format!("{}{}", col_idx_to_excel_letters(bal_col), excel_row_1based);
            let nav_ref = format!("{}{}", col_idx_to_excel_letters(nav_col), excel_row_1based);
            let val_formula = Formula::new(format!("=ROUND({}*{},2)", bal_ref, nav_ref))
                .set_result(format!("{:.2}", round2(cell.value)));
            worksheet
                .write_formula_with_format(excel_row, val_col, val_formula, &fmt_currency)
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
            .write_formula_with_format(excel_row, col_tot_amt, tot_amt_formula, &fmt_currency)
            .ok();
        worksheet
            .write_formula_with_format(excel_row, col_tot_cum, tot_cum_formula, &fmt_currency)
            .ok();
        worksheet
            .write_formula_with_format(excel_row, col_tot_val, tot_val_formula, &fmt_currency)
            .ok();

        let pnl_fmt = if profit_loss >= 0.0 {
            &fmt_gain_pos
        } else {
            &fmt_gain_neg
        };
        worksheet
            .write_formula_with_format(excel_row, col_pnl, pnl_formula, pnl_fmt)
            .ok();

        let chg_fmt = if change_from_prev >= 0.0 {
            &fmt_gain_pos
        } else {
            &fmt_gain_neg
        };
        worksheet
            .write_formula_with_format(excel_row, col_chg, chg_formula, chg_fmt)
            .ok();

        worksheet
            .write_formula_with_format(excel_row, col_abs_pct, abs_pct_formula, &fmt_pct)
            .ok();

        worksheet
            .write_number_with_format(excel_row, col_xirr, daily_xirr, &fmt_pct)
            .ok();

        let remark = if active_funds_total == 0 {
            "Exited All"
        } else if active_funds_with_nav >= active_funds_total {
            "All Fund NAV"
        } else {
            "Partial NAV"
        };
        worksheet
            .write_string_with_format(excel_row, col_rem, remark, &fmt_text)
            .ok();
        worksheet
            .write_string_with_format(excel_row, col_date2, &date_str, &fmt_date)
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

/// Fast warm-started Newton-Raphson XIRR solver for daily time-series rows.
fn solve_fast_xirr(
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

/// Converts a 0-based column index (`0 -> A`, `25 -> Z`, `26 -> AA`) into Excel column letters.
fn col_idx_to_excel_letters(mut col: u16) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = (col % 26) as u8;
        chars.push((b'A' + rem) as char);
        if col < 26 {
            break;
        }
        col = (col / 26) - 1;
    }
    chars.into_iter().rev().collect()
}

#[inline]
fn round2(val: f64) -> f64 {
    let r = (val * 100.0).round() / 100.0;
    if r.abs() < 0.005 { 0.0 } else { r }
}

#[inline]
fn round4(val: f64) -> f64 {
    let r = (val * 10000.0).round() / 10000.0;
    if r.abs() < 0.00005 { 0.0 } else { r }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_portfolio_xlsx_produces_valid_workbook() {
        let txs = vec![PortfolioTxRow {
            folio_no: "12345/67".into(), isin: "INF879O01027".into(), scheme_code: Some(122639),
            fund_name: "Parag Parikh Flexi Cap".into(), category: "Equity".into(),
            tx_date: "2026-12-01".into(), tx_type: "SIP".into(), description: "SIP".into(),
            units: 50.0, nav: 100.0, gross_amount: 5000.0, stamp_duty: 0.25, stt: 0.0, net_amount: 4999.75,
        }];
        let mut hists = HashMap::new();
        let mut navs = BTreeMap::new();
        navs.insert(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 100.0);
        navs.insert(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), 105.0);
        hists.insert("INF879O01027".to_string(), navs);

        let bytes = generate_portfolio_xlsx(&txs, &hists, Some("2026-12-01"), Some("2026-12-15")).unwrap();
        assert!(bytes.len() > 2000);
        assert_eq!(&bytes[0..2], b"PK");
    }
}
