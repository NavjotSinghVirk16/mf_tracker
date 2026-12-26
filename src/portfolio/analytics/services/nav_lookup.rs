use super::fifo::PortfolioTxRow;
use crate::state::{NavProvider, NavSnapshotInfo};
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashMap};

pub type NavSnapshot = NavSnapshotInfo;

pub fn fetch_nav_snapshots(nav_provider: &dyn NavProvider, txs: &[PortfolioTxRow]) -> Result<(HashMap<i64, NavSnapshot>, HashMap<String, NavSnapshot>), String> {
    let codes: Vec<i64> = txs.iter().filter_map(|t| t.scheme_code).collect();
    let isins: Vec<String> = txs.iter().map(|t| t.isin.clone()).collect();
    nav_provider.get_nav_snapshots(&codes, &isins)
}

pub fn fetch_full_nav_histories(nav_provider: &dyn NavProvider, txs: &[PortfolioTxRow]) -> Result<HashMap<String, BTreeMap<NaiveDate, f64>>, String> {
    let items: Vec<(String, Option<i64>)> = txs.iter().map(|t| (t.isin.clone(), t.scheme_code)).collect();
    nav_provider.get_full_nav_histories(&items)
}
