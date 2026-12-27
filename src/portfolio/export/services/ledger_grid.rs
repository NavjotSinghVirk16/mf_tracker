use crate::portfolio::{analytics::PortfolioTxRow, config::PortfolioConfig};
use chrono::{Datelike, NaiveDate, Weekday};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct FundKey { pub folio: String, pub isin: String }

#[derive(Debug, Clone)]
pub(super) struct FundMeta {
    pub folio: String, pub isin: String, pub scheme_code: Option<i64>,
    pub fund_name: String, pub first_tx_date: NaiveDate,
}

#[derive(Debug, Clone, Default)]
pub(super) struct DailyTxAgg { pub cashflow: f64, pub units: f64, pub tx_nav: Option<f64> }

pub(super) struct LedgerGrid {
    pub funds: Vec<FundMeta>,
    pub tx_by_fund_date: HashMap<FundKey, BTreeMap<NaiveDate, DailyTxAgg>>,
    pub timeline: Vec<NaiveDate>,
    pub start_date: NaiveDate,
    pub filter_from: Option<NaiveDate>,
}

pub(super) fn build_ledger_grid(
    transactions: &[PortfolioTxRow],
    nav_histories: &HashMap<String, BTreeMap<NaiveDate, f64>>,
    from_filter: Option<&str>,
    to_filter: Option<&str>,
) -> Result<LedgerGrid, String> {
    if transactions.is_empty() { return Err("No portfolio transactions available to export".to_string()); }
    let filter_from = from_filter.and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    let filter_to = to_filter.and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok());
    let rev_win = PortfolioConfig::load().reversal_match_window_days;
    let (mut funds_map, mut tx_by_fund_date, mut all_tx_dates) = (BTreeMap::new(), HashMap::new(), BTreeSet::new());
    let (mut min_date, mut max_date): (Option<NaiveDate>, Option<NaiveDate>) = (None, None);
    for tx in transactions {
        let Ok(d) = NaiveDate::parse_from_str(tx.tx_date.trim(), "%Y-%m-%d") else { continue };
        min_date = Some(min_date.map_or(d, |m| m.min(d))); max_date = Some(max_date.map_or(d, |m| m.max(d))); all_tx_dates.insert(d);
        let key = FundKey { folio: tx.folio_no.trim().to_string(), isin: tx.isin.trim().to_uppercase() };
        let meta = funds_map.entry(key.clone()).or_insert_with(|| FundMeta { folio: key.folio.clone(), isin: key.isin.clone(), scheme_code: tx.scheme_code, fund_name: tx.fund_name.trim().to_string(), first_tx_date: d });
        if d < meta.first_tx_date { meta.first_tx_date = d; }
        if !tx.fund_name.trim().is_empty() { meta.fund_name = tx.fund_name.trim().to_string(); }
        if meta.scheme_code.is_none() { meta.scheme_code = tx.scheme_code; }
        let is_rev = crate::utils::is_reversal_description(&tx.tx_type, &tx.description)
            || (tx.units < -1e-9 && transactions.iter().any(|o| o.folio_no == tx.folio_no && o.isin.eq_ignore_ascii_case(&tx.isin) && o.units > 1e-9 && (o.units - tx.units.abs()).abs() <= 1e-4 && (o.gross_amount.abs() - tx.gross_amount.abs()).abs() <= 1.0 && NaiveDate::parse_from_str(o.tx_date.trim(), "%Y-%m-%d").map(|od| (d - od).num_days().abs() <= rev_win).unwrap_or(false)));
        let cf = if is_rev && tx.units < 0.0 { tx.gross_amount.abs() } else if tx.units > 0.0 { -tx.gross_amount.abs() } else if tx.units < 0.0 || tx.tx_type.eq_ignore_ascii_case("DIVIDEND") { tx.net_amount.abs() } else { -tx.gross_amount.abs() };
        let agg = tx_by_fund_date.entry(key).or_insert_with(BTreeMap::new).entry(d).or_insert_with(DailyTxAgg::default);
        agg.cashflow += cf; agg.units += tx.units;
        if tx.nav > 0.0 { agg.tx_nav = Some(tx.nav); }
    }
    let Some(start_date) = min_date else { return Err("No valid transaction dates found".to_string()) };
    let today = chrono::Local::now().date_naive();
    let end_date = filter_to.map_or(max_date.unwrap_or(today).max(today), |ft| max_date.unwrap_or(today).max(today).min(ft));
    let mut funds: Vec<FundMeta> = funds_map.into_values().collect();
    funds.sort_by(|a, b| a.first_tx_date.cmp(&b.first_tx_date).then_with(|| a.fund_name.cmp(&b.fund_name)).then_with(|| a.folio.cmp(&b.folio)));
    let mut nav_union = BTreeSet::new();
    for h in nav_histories.values() { nav_union.extend(h.keys().copied().filter(|&d| d >= start_date && d <= end_date)); }
    let (mut timeline, mut cur) = (Vec::new(), start_date);
    while cur <= end_date {
        if !matches!(cur.weekday(), Weekday::Sat | Weekday::Sun) || all_tx_dates.contains(&cur) || nav_union.contains(&cur) { timeline.push(cur); }
        cur += chrono::Duration::days(1);
    }
    Ok(LedgerGrid { funds, tx_by_fund_date, timeline, start_date, filter_from })
}
