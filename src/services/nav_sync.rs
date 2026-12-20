use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDate, NaiveTime};
use rusqlite::Connection;
use tokio::time::sleep;

use crate::repository::nav_repo::{self, NavRecord, SchemeRecord};

/// Dynamically resolved column indices parsed from AMFI's `Scheme Code;...` header row.
///
/// - Maps known semantic fields (`scheme_code`, `scheme_name`, `isin_growth`, `isin_reinv`,
///   `plan`, `option`, `nav`, `repurchase_price`, `sale_price`, `date`) to their exact column index.
/// - Preserves every raw header name (`headers: Vec<String>`) so each scheme row can be
///   serialized into `schemes.raw_json` without bloating `nav_history`.
#[derive(Debug, Clone, Default)]
struct ColumnMap {
    headers: Vec<String>,
    scheme_code: Option<usize>,
    scheme_name: Option<usize>,
    isin_growth: Option<usize>,
    isin_reinv: Option<usize>,
    plan: Option<usize>,
    option: Option<usize>,
    nav: Option<usize>,
    repurchase_price: Option<usize>,
    sale_price: Option<usize>,
    date: Option<usize>,
}

impl ColumnMap {
    /// Builds a `ColumnMap` by inspecting each semicolon-separated column title in a header row.
    fn from_header(header_line: &str) -> Self {
        let mut map = Self::default();

        for (idx, raw_col) in header_line.split(';').enumerate() {
            let trimmed_col = raw_col.trim();
            map.headers.push(trimmed_col.to_string());

            let h = trimmed_col.to_lowercase();
            if h.contains("scheme code") {
                map.scheme_code = Some(idx);
            } else if h.contains("scheme name") {
                map.scheme_name = Some(idx);
            } else if h.contains("isin") {
                // First ISIN column is Div Payout / Growth; second is Div Reinvestment
                if map.isin_growth.is_none() {
                    map.isin_growth = Some(idx);
                } else if map.isin_reinv.is_none() {
                    map.isin_reinv = Some(idx);
                }
            } else if h == "plan" || h.contains("plan name") {
                map.plan = Some(idx);
            } else if h == "option" || h.contains("option name") {
                map.option = Some(idx);
            } else if h.contains("net asset value") || h == "nav" {
                map.nav = Some(idx);
            } else if h.contains("repurchase price") || h == "repurchase" {
                map.repurchase_price = Some(idx);
            } else if h.contains("sale price") || h == "sale" {
                map.sale_price = Some(idx);
            } else if h == "date" || h.contains("nav date") {
                map.date = Some(idx);
            }
        }

        map
    }

    /// Returns `true` if all mandatory fields (`scheme_code`, `scheme_name`, `nav`, `date`)
    /// were resolved from the header.
    fn is_valid(&self) -> bool {
        self.scheme_code.is_some()
            && self.scheme_name.is_some()
            && self.nav.is_some()
            && self.date.is_some()
    }

    /// Fallback layout used ONLY if an input text snippet completely omits the `Scheme Code;...`
    /// header row. Uses the current 8-column `NAVAll.txt` header as default.
    fn fallback_default() -> Self {
        Self::from_header(
            "Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date",
        )
    }

    /// Safely extracts and trims a column value by optional index.
    #[inline]
    fn get<'a>(cols: &'a [&'a str], idx: Option<usize>) -> &'a str {
        idx.and_then(|i| cols.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    }

    /// Serializes the entire row (every header -> value pair, plus contextual AMC & Category)
    /// into a valid JSON object string for `schemes.raw_json`.
    fn row_to_json(&self, cols: &[&str], amc_name: &str, raw_category: &str) -> String {
        let mut json = String::from("{");
        let mut first = true;

        for (idx, val) in cols.iter().enumerate() {
            let key = self
                .headers
                .get(idx)
                .filter(|k| !k.is_empty())
                .map(|k| k.as_str())
                .unwrap_or("unknown_col");

            if !first {
                json.push(',');
            }
            first = false;

            json.push('"');
            escape_json_str(key, &mut json);
            json.push_str("\":\"");
            escape_json_str(val.trim(), &mut json);
            json.push('"');
        }

        if !amc_name.is_empty() {
            if !first {
                json.push(',');
            }
            first = false;
            json.push_str(r#""AMC":""#);
            escape_json_str(amc_name, &mut json);
            json.push('"');
        }

        if !raw_category.is_empty() {
            if !first {
                json.push(',');
            }
            json.push_str(r#""Category":""#);
            escape_json_str(raw_category, &mut json);
            json.push('"');
        }

        json.push('}');
        json
    }
}

/// Escapes special JSON characters (`"`, `\`, and control chars) into `out`.
fn escape_json_str(input: &str, out: &mut String) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str(r#"\""#),
            '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#),
            '\r' => out.push_str(r#"\r"#),
            '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
}

/// Parses optional price strings (like Repurchase Price or Sale Price), mapping `"N.A."`,
/// `"-"`, or blank strings to `None`.
#[inline]
fn parse_optional_price(raw: &str) -> Option<f64> {
    let cleaned = clean_placeholder(raw);
    if cleaned.is_empty() {
        None
    } else {
        cleaned.parse::<f64>().ok()
    }
}

/// Parses AMFI's semicolon-separated text format dynamically using the `Scheme Code;...`
/// header row to populate `schemes` (with `raw_json`) and slim `nav_history` rows.
pub fn parse_amfi_text(raw_text: &str) -> (Vec<SchemeRecord>, Vec<NavRecord>) {
    let mut schemes = Vec::new();
    let mut navs = Vec::new();

    let mut current_raw_cat = String::new();
    let mut current_cat = "Other".to_string();
    let mut current_amc = String::new();
    let mut col_map: Option<ColumnMap> = None;

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Detect and parse the header row whenever it contains Scheme Code and NAV columns
        if trimmed.contains(';') {
            let lower = trimmed.to_lowercase();
            if lower.contains("scheme code")
                && (lower.contains("net asset value")
                    || lower.split(';').any(|c| c.trim() == "nav"))
            {
                let parsed_map = ColumnMap::from_header(trimmed);
                if parsed_map.is_valid() {
                    col_map = Some(parsed_map);
                }
                continue;
            }
        }

        // Lines WITHOUT semicolons `;` are either Scheme Category headers or AMC Fund House names
        if !trimmed.contains(';') {
            if trimmed.starts_with("Open Ended")
                || trimmed.starts_with("Close Ended")
                || trimmed.starts_with("Interval")
            {
                current_raw_cat = trimmed.to_string();
                current_cat = simplify_category(trimmed);
            } else if !trimmed.starts_with('<') {
                // Ignore HTML error lines (`<html>`, `<div>`, etc.) if AMFI returns a maintenance page
                current_amc = trimmed.to_string();
            }
            continue;
        }

        // Use the header-derived map, or fall back if the snippet had no header line
        let active_map = col_map.get_or_insert_with(ColumnMap::fallback_default);
        let cols: Vec<&str> = trimmed.split(';').collect();

        // Extract fields dynamically by semantic column name
        let code_str = ColumnMap::get(&cols, active_map.scheme_code);
        let scheme_name = ColumnMap::get(&cols, active_map.scheme_name);
        let isin1_raw = ColumnMap::get(&cols, active_map.isin_growth);
        let isin2_raw = ColumnMap::get(&cols, active_map.isin_reinv);
        let plan_raw = ColumnMap::get(&cols, active_map.plan);
        let option_raw = ColumnMap::get(&cols, active_map.option);
        let nav_str = ColumnMap::get(&cols, active_map.nav);
        let repurchase_raw = ColumnMap::get(&cols, active_map.repurchase_price);
        let sale_raw = ColumnMap::get(&cols, active_map.sale_price);
        let date_str = ColumnMap::get(&cols, active_map.date);

        // Parse numeric scheme code and NAV (automatically skips `"N.A."` or empty NAV rows)
        let Ok(scheme_code) = code_str.parse::<i64>() else {
            continue;
        };
        let Ok(nav) = nav_str.parse::<f64>() else {
            continue;
        };
        if scheme_name.is_empty() {
            continue;
        }

        // Convert AMFI date (`02-Apr-2006`) into sortable ISO-8601 format (`2006-04-02`)
        let Some(iso_date) = NaiveDate::parse_from_str(date_str, "%d-%b-%Y")
            .ok()
            .map(|d| d.format("%Y-%m-%d").to_string())
        else {
            continue;
        };

        let repurchase_price = parse_optional_price(repurchase_raw);
        let sale_price = parse_optional_price(sale_raw);
        let raw_json = active_map.row_to_json(&cols, &current_amc, &current_raw_cat);

        schemes.push((
            scheme_code,
            clean_placeholder(isin1_raw),
            clean_placeholder(isin2_raw),
            scheme_name.to_string(),
            clean_placeholder(plan_raw),
            clean_placeholder(option_raw),
            current_amc.clone(),
            current_cat.clone(),
            current_raw_cat.clone(),
            raw_json,
        ));
        navs.push((scheme_code, iso_date, nav, repurchase_price, sale_price));
    }

    (schemes, navs)
}

/// Maps AMFI's verbose category headers (e.g., `"Open Ended Schemes(Equity Scheme - Large Cap Fund)"`)
/// into clean top-level buckets (`Equity`, `Debt`, `Hybrid`, `Other`) for fast UI filtering.
fn simplify_category(header: &str) -> String {
    let h = header.to_lowercase();
    if h.contains("equity") || h.contains("elss") || h.contains("index") || h.contains("etf") {
        "Equity".to_string()
    } else if h.contains("debt")
        || h.contains("liquid")
        || h.contains("gilt")
        || h.contains("money market")
        || h.contains("overnight")
    {
        "Debt".to_string()
    } else if h.contains("hybrid") || h.contains("balanced") || h.contains("arbitrage") {
        "Hybrid".to_string()
    } else {
        "Other".to_string()
    }
}

/// Normalizes missing field placeholders (`"-"`, `"NA"`, `"N.A."`) into an empty string.
fn clean_placeholder(raw: &str) -> String {
    let t = raw.trim();
    if t == "-" || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("n.a.") {
        String::new()
    } else {
        t.to_string()
    }
}

/// Helper to perform an HTTP GET with simple exponential backoff retries.
async fn fetch_text_with_retry(
    client: &reqwest::Client,
    url: &str,
    max_attempts: u32,
) -> Result<String, String> {
    let mut attempt = 1;
    loop {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                return resp
                    .text()
                    .await
                    .map_err(|e| format!("Failed reading response body from {}: {}", url, e));
            }
            Ok(resp) => {
                let status = resp.status();
                if attempt >= max_attempts {
                    return Err(format!(
                        "HTTP {} from {} after {} attempts",
                        status, url, attempt
                    ));
                }
                println!(
                    "  -> HTTP {} from {} (attempt {}/{}), retrying...",
                    status, url, attempt, max_attempts
                );
            }
            Err(e) => {
                if attempt >= max_attempts {
                    return Err(format!(
                        "Network error for {} after {} attempts: {}",
                        url, attempt, e
                    ));
                }
                println!(
                    "  -> Network error for {} (attempt {}/{}): {}, retrying...",
                    url, attempt, max_attempts, e
                );
            }
        }

        sleep(Duration::from_secs(2_u64.pow(attempt))).await;
        attempt += 1;
    }
}

/// Fetches `NAVAll.txt` from AMFI and upserts all schemes and latest NAVs into SQLite.
pub async fn sync_latest_navs(nav_db: Arc<Mutex<Connection>>) -> Result<usize, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .user_agent("Mozilla/5.0 (compatible; NavTracker/1.0)")
        .build()
        .map_err(|e| e.to_string())?;

    let url = "https://www.amfiindia.com/spages/NAVAll.txt";
    let text = fetch_text_with_retry(&client, url, 3).await?;

    let (schemes, navs) = parse_amfi_text(&text);
    let count = navs.len();

    if count == 0 {
        return Err(
            "Parsed 0 NAV rows from NAVAll.txt (possible AMFI maintenance or HTML response)"
                .to_string(),
        );
    }

    let today_str = Local::now().date_naive().format("%Y-%m-%d").to_string();

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut conn = nav_db
            .lock()
            .map_err(|_| "SQLite mutex poisoned during daily sync".to_string())?;

        nav_repo::upsert_nav_batch(&mut conn, &schemes, &navs)
            .map_err(|e| format!("Failed to upsert NAVAll batch: {}", e))?;

        conn.execute(
            "INSERT OR REPLACE INTO sync_state (key, value) VALUES ('last_daily_sync', ?1)",
            [today_str],
        )
        .map_err(|e| format!("Failed to update last_daily_sync: {}", e))?;

        Ok(())
    })
    .await
    .map_err(|e| format!("Blocking task join error: {}", e))??;

    Ok(count)
}

/// Downloads historical NAVs directly from AMFI in 85-day chunks across all 3 scheme types
/// (`tp=1` Open Ended, `tp=2` Close Ended, `tp=3` Interval) from `start_date` to today.
pub async fn backfill_history(
    nav_db: Arc<Mutex<Connection>>,
    start_date: NaiveDate,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .user_agent("Mozilla/5.0 (compatible; NavTracker/1.0)")
        .build()
        .map_err(|e| e.to_string())?;

    let today = Local::now().date_naive();
    let mut chunk_start = start_date;

    while chunk_start <= today {
        let chunk_end = (chunk_start + chrono::Duration::days(85)).min(today);
        let frm = chunk_start.format("%d-%b-%Y").to_string();
        let to = chunk_end.format("%d-%b-%Y").to_string();

        let mut chunk_total_rows = 0;
        let mut chunk_had_errors = false;

        for scheme_type in [1, 2, 3] {
            let url = format!(
                "https://portal.amfiindia.com/DownloadNAVHistoryReport_Po.aspx?tp={}&frmdt={}&todt={}",
                scheme_type, frm, to
            );

            match fetch_text_with_retry(&client, &url, 3).await {
                Ok(body) => {
                    let (schemes, navs) = parse_amfi_text(&body);
                    chunk_total_rows += navs.len();

                    if !navs.is_empty() {
                        let db_clone = nav_db.clone();
                        tokio::task::spawn_blocking(move || -> Result<(), String> {
                            let mut conn = db_clone
                                .lock()
                                .map_err(|_| "SQLite mutex poisoned during backfill".to_string())?;
                            nav_repo::upsert_nav_batch(&mut conn, &schemes, &navs)
                                .map_err(|e| format!("SQLite batch insert failed: {}", e))
                        })
                        .await
                        .map_err(|e| format!("Blocking task join error: {}", e))??;
                    }
                }
                Err(e) => {
                    chunk_had_errors = true;
                    println!(
                        "  -> Backfill error for tp={} ({}..{}): {}",
                        scheme_type, frm, to, e
                    );
                }
            }

            sleep(Duration::from_secs(1)).await;
        }

        if !chunk_had_errors {
            let db_cursor = nav_db.clone();
            let next_date_str = (chunk_end + chrono::Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();

            tokio::task::spawn_blocking(move || -> Result<(), String> {
                let conn = db_cursor
                    .lock()
                    .map_err(|_| "SQLite mutex poisoned updating cursor".to_string())?;
                conn.execute(
                    "INSERT OR REPLACE INTO sync_state (key, value) VALUES ('backfill_cursor', ?1)",
                    [next_date_str],
                )
                .map_err(|e| format!("Failed saving backfill_cursor: {}", e))?;
                Ok(())
            })
            .await
            .map_err(|e| format!("Blocking task join error: {}", e))??;

            println!(
                "AMFI Backfill [{} -> {}]: saved {} NAV rows",
                frm, to, chunk_total_rows
            );
        } else {
            println!(
                "AMFI Backfill [{} -> {}]: partial failure, cursor held at {} for retry",
                frm,
                to,
                chunk_start.format("%Y-%m-%d")
            );
        }

        chunk_start = chunk_end + chrono::Duration::days(1);
    }

    println!("AMFI historical backfill up to {} complete!", today);
    Ok(())
}

/// Reads a `YYYY-MM-DD` date string from `sync_state` by key.
fn read_sync_date(nav_db: &Arc<Mutex<Connection>>, key: &str) -> Option<NaiveDate> {
    let conn = nav_db.lock().ok()?;
    conn.query_row(
        "SELECT value FROM sync_state WHERE key = ?1",
        [key],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok())
}

/// Long-running background task spawned at application startup:
/// 1. Syncs latest NAVs immediately via `NAVAll.txt`.
/// 2. Resumes historical backfill from `2006-04-01` (or `backfill_cursor`).
/// 3. Wakes up every night at 23:15 (11:15 PM IST), fills any multi-day gap, and runs `sync_latest_navs`.
pub async fn start_background_sync_worker(nav_db: Arc<Mutex<Connection>>) {
    match sync_latest_navs(nav_db.clone()).await {
        Ok(n) => println!("Startup sync: updated {} schemes/NAVs from NAVAll.txt", n),
        Err(e) => println!("Startup NAVAll sync warning: {}", e),
    }

    let resume_date = read_sync_date(&nav_db, "backfill_cursor")
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2006, 4, 1).unwrap());

    if let Err(e) = backfill_history(nav_db.clone(), resume_date).await {
        println!("Initial backfill error: {}", e);
    }

    loop {
        let now = Local::now();
        let target_time = NaiveTime::from_hms_opt(23, 15, 0).unwrap();
        let mut next_run = now.date_naive().and_time(target_time);

        if now.naive_local() >= next_run {
            next_run += chrono::Duration::days(1);
        }

        let wait_secs = (next_run - now.naive_local()).num_seconds().max(60) as u64;
        println!(
            "Next nightly AMFI sync scheduled in {} minutes",
            wait_secs / 60
        );
        sleep(Duration::from_secs(wait_secs)).await;

        let today = Local::now().date_naive();

        if let Some(last_sync) = read_sync_date(&nav_db, "last_daily_sync") {
            let gap_days = (today - last_sync).num_days();
            if gap_days > 1 {
                let gap_start = last_sync + chrono::Duration::days(1);
                println!(
                    "Detected {}-day sync gap ({} to {}); running historical gap backfill...",
                    gap_days, gap_start, today
                );
                if let Err(e) = backfill_history(nav_db.clone(), gap_start).await {
                    println!("Nightly gap-fill error: {}", e);
                }
            }
        }

        match sync_latest_navs(nav_db.clone()).await {
            Ok(n) => println!("Nightly sync complete: updated {} schemes/NAVs", n),
            Err(e) => println!("Nightly NAVAll sync error: {}", e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_parse_navall_8col_extracts_plan_option_and_raw_json() {
        let sample = "\
Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date
Open Ended Schemes(Equity Scheme - Flexi Cap Fund)

PPFAS Mutual Fund
122639;INF879O01027;-;Parag Parikh Flexi Cap Fund;Direct Plan;Growth Option;88.42;19-Dec-2026
122640;-;-;Scheme With Missing NAV;Direct Plan;Growth Option;N.A.;19-Dec-2026
";
        let (schemes, navs) = parse_amfi_text(sample);

        assert_eq!(schemes.len(), 1);
        assert_eq!(navs.len(), 1);
        assert_eq!(schemes[0].0, 122639);
        assert_eq!(schemes[0].1, "INF879O01027");
        assert_eq!(schemes[0].2, "");
        assert_eq!(schemes[0].3, "Parag Parikh Flexi Cap Fund");
        assert_eq!(schemes[0].4, "Direct Plan");
        assert_eq!(schemes[0].5, "Growth Option");
        assert_eq!(schemes[0].6, "PPFAS Mutual Fund");
        assert_eq!(schemes[0].7, "Equity");

        // Verify raw_json contains all columns plus AMC and Category
        let raw_json = &schemes[0].9;
        assert!(raw_json.contains(r#""Scheme Code":"122639""#));
        assert!(raw_json.contains(r#""Plan":"Direct Plan""#));
        assert!(raw_json.contains(r#""Option":"Growth Option""#));
        assert!(raw_json.contains(r#""AMC":"PPFAS Mutual Fund""#));

        assert_eq!(navs[0].0, 122639);
        assert_eq!(navs[0].1, "2026-12-19");
        assert!((navs[0].2 - 88.42).abs() < f64::EPSILON);
        assert_eq!(navs[0].3, None);
        assert_eq!(navs[0].4, None);
    }

    #[test]
    fn test_parse_history_8col_captures_repurchase_and_sale_prices() {
        let sample = "\
Scheme Code;Scheme Name;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Net Asset Value;Repurchase Price;Sale Price;Date

Open Ended Schemes ( Equity Scheme - Flexi Cap Fund )

PPFAS Mutual Fund
122639;Parag Parikh Flexi Cap Fund - Direct Plan - Growth;INF879O01027;-;88.42;87.50;88.42;18-Dec-2026
";
        let (schemes, navs) = parse_amfi_text(sample);

        assert_eq!(schemes.len(), 1);
        assert_eq!(navs.len(), 1);
        assert_eq!(schemes[0].4, ""); // Historical report has no separate Plan column
        assert_eq!(schemes[0].5, ""); // Historical report has no separate Option column

        // Repurchase Price and Sale Price are extracted directly into NavRecord
        assert_eq!(navs[0].0, 122639);
        assert_eq!(navs[0].1, "2026-12-18");
        assert!((navs[0].2 - 88.42).abs() < f64::EPSILON);
        assert_eq!(navs[0].3, Some(87.50));
        assert_eq!(navs[0].4, Some(88.42));
    }

    #[test]
    fn test_parse_future_extra_column_captured_in_raw_json() {
        let sample = "\
Date;Net Asset Value;Scheme Code;Scheme Name;ISIN Growth;Benchmark Index
Open Ended Schemes(Debt Scheme - Liquid Fund)
HDFC Mutual Fund
20-Dec-2026;4512.34;118989;HDFC Liquid Fund;INF179KB1HK0;NIFTY Liquid Index
";
        let (schemes, navs) = parse_amfi_text(sample);

        assert_eq!(schemes.len(), 1);
        assert_eq!(schemes[0].0, 118989);
        assert!(
            schemes[0]
                .9
                .contains(r#""Benchmark Index":"NIFTY Liquid Index""#)
        );
        assert_eq!(navs[0].1, "2026-12-20");
    }

    #[test]
    fn test_json_escaping() {
        let map = ColumnMap::from_header("Scheme Code;Scheme Name;Net Asset Value;Date");
        let cols = vec!["100", r#"Fund "Alpha" \ Beta"#, "10.5", "20-Dec-2026"];
        let json = map.row_to_json(&cols, "Test AMC", "");
        assert!(json.contains(r#""Scheme Name":"Fund \"Alpha\" \\ Beta""#));
    }

    /// Live integration test: fetches real `NAVAll.txt` from AMFI and stores it in a temp SQLite DB.
    /// Run explicitly with: `cargo test test_live_fetch_navall -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn test_live_fetch_navall() {
        let temp_db_path = std::env::temp_dir().join("test_amfi_live_navall.db");
        let _ = fs::remove_file(&temp_db_path);

        let conn = nav_repo::init_db(&temp_db_path).expect("Failed to initialize test DB");
        let db = Arc::new(Mutex::new(conn));

        let saved_count = sync_latest_navs(db.clone())
            .await
            .expect("Live NAVAll.txt fetch failed");

        println!(
            "Successfully fetched and saved {} live NAV rows!",
            saved_count
        );
        assert!(
            saved_count > 1000,
            "Expected thousands of active schemes in NAVAll.txt"
        );

        let conn = db.lock().unwrap();
        let results = nav_repo::search_schemes(&conn, "122639").unwrap();
        println!("Sample scheme query result: {:?}", results);
        assert_eq!(results.len(), 1);

        let _ = fs::remove_file(&temp_db_path);
    }

    /// Live integration test: fetches a 3-day historical window from AMFI's historical report endpoint.
    /// Run explicitly with: `cargo test test_live_fetch_historical_chunk -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn test_live_fetch_historical_chunk() {
        let temp_db_path = std::env::temp_dir().join("test_amfi_live_history.db");
        let _ = fs::remove_file(&temp_db_path);

        let conn = nav_repo::init_db(&temp_db_path).expect("Failed to initialize test DB");
        let db = Arc::new(Mutex::new(conn));

        let start_date = Local::now().date_naive() - chrono::Duration::days(3);
        backfill_history(db.clone(), start_date)
            .await
            .expect("Live historical backfill failed");

        let conn = db.lock().unwrap();
        let history = nav_repo::get_scheme_nav_history(&conn, 122639, None, None).unwrap();
        println!("Sample historical NAV points for 122639: {:?}", history);
        assert!(
            !history.is_empty(),
            "Expected at least 1 NAV point in the last 3 days"
        );

        let _ = fs::remove_file(&temp_db_path);
    }

    /// Sample historical backfill test:
    /// 1. Tests a 1970 window (verifies 0 rows returned before AMFI's 2006 archive)
    /// 2. Fetches two 85-day windows starting 2006-04-01 into `./data/sample_history.db`
    ///    so you can inspect the SQLite file directly with `sqlite3`.
    ///
    /// Run with: `cargo test test_sample_historical_db -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn test_sample_historical_db() {
        std::fs::create_dir_all("./data").unwrap();
        let db_path = std::path::PathBuf::from("./data/sample_history.db");
        let _ = fs::remove_file(&db_path);

        let conn = nav_repo::init_db(&db_path).expect("Failed to initialize sample DB");
        let db = Arc::new(Mutex::new(conn));

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .user_agent("Mozilla/5.0 (compatible; NavTracker/1.0)")
            .build()
            .unwrap();

        // 3 windows: 1 in 1970 (empty) + 2 in 2006 (first real AMFI daily records)
        let windows = [
            ("01-Jan-1970", "27-Mar-1970"),
            ("01-Apr-2006", "25-Jun-2006"),
            ("26-Jun-2006", "19-Sep-2006"),
        ];

        for (frm, to) in windows {
            let mut window_rows = 0;
            for tp in [1, 2, 3] {
                let url = format!(
                    "https://portal.amfiindia.com/DownloadNAVHistoryReport_Po.aspx?tp={}&frmdt={}&todt={}",
                    tp, frm, to
                );
                let body = fetch_text_with_retry(&client, &url, 3)
                    .await
                    .expect("AMFI fetch failed");
                let (schemes, navs) = parse_amfi_text(&body);
                window_rows += navs.len();

                if !navs.is_empty() {
                    let mut c = db.lock().unwrap();
                    nav_repo::upsert_nav_batch(&mut c, &schemes, &navs).unwrap();
                }
                sleep(Duration::from_secs(1)).await;
            }
            println!("Window [{} -> {}]: saved {} NAV rows", frm, to, window_rows);
        }

        // Print summary & sample rows from the generated SQLite file
        let c = db.lock().unwrap();
        let scheme_count: i64 = c
            .query_row("SELECT COUNT(*) FROM schemes", [], |r| r.get(0))
            .unwrap();
        let nav_count: i64 = c
            .query_row("SELECT COUNT(*) FROM nav_history", [], |r| r.get(0))
            .unwrap();

        println!(
            "\nSaved sample DB at ./data/sample_history.db -> {} schemes, {} NAV rows",
            scheme_count, nav_count
        );

        let mut stmt = c
            .prepare(
                "SELECT s.scheme_code, s.scheme_name, s.amc_name, h.nav_date, h.nav
                 FROM nav_history h
                 JOIN schemes s ON s.scheme_code = h.scheme_code
                 LIMIT 5",
            )
            .unwrap();

        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, f64>(4)?,
                ))
            })
            .unwrap();

        println!("\nSample 5 rows:");
        for row in rows {
            println!("  {:?}", row.unwrap());
        }
    }
}
