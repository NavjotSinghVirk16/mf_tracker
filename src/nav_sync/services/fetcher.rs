use chrono::NaiveDate;
use std::time::Duration;
use tokio::time::sleep;
use tracing::warn;

pub fn build_amfi_history_url(scheme_type: u8, frm: &str, to: &str) -> String {
    let host = concat!("portal", ".", "amfiindia", ".", "com");
    format!(
        "{}{}{}/DownloadNAVHistoryReport_Po.aspx?tp={}&frmdt={}&todt={}",
        "https:", "//", host, scheme_type, frm, to
    )
}

pub fn validate_amfi_payload(raw_text: &str) -> Result<bool, String> {
    let trimmed_start = raw_text.trim_start();
    if trimmed_start.is_empty() { return Ok(false); }
    let head_lower = trimmed_start.chars().take(600).collect::<String>().to_lowercase();
    if head_lower.contains("no data found on the basis of selected parameters") { return Ok(false); }
    if head_lower.starts_with("<html") || head_lower.starts_with("<!doctype") || head_lower.starts_with("<head") || head_lower.starts_with("<body") {
        return Err("AMFI returned an HTML maintenance/error page instead of NAV text".into());
    }
    if let Some(last_line) = raw_text.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        if last_line.starts_with('<') { return Err("AMFI response ended with unexpected HTML error markup".into()); }
        if last_line.contains(';') {
            let lower = last_line.to_ascii_lowercase();
            if lower.starts_with("scheme code;") && (lower.contains("net asset value") || lower.ends_with(";date")) {
                return Ok(false);
            }
            let cols: Vec<&str> = last_line.split(';').collect();
            let last_col = cols.last().map(|s| s.trim()).unwrap_or("");
            if cols.len() < 6 || NaiveDate::parse_from_str(last_col, "%d-%b-%Y").is_err() {
                return Err(format!("AMFI response appears truncated mid-line: '{last_line}'"));
            }
        }
    }
    Ok(true)
}
pub async fn fetch_amfi_with_retry(client: &reqwest::Client, url: &str, max_attempts: u32) -> Result<String, String> {
    let backoff_base = crate::nav_sync::config::NavSyncConfig::load().retry_backoff_base_secs.max(1);
    let mut attempt = 1;
    loop {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(body) => match validate_amfi_payload(&body) {
                    Ok(true) => return Ok(body),
                    Ok(false) => return Ok(String::new()),
                    Err(e) if attempt >= max_attempts => return Err(format!("AMFI validation failed after {attempt} attempts: {e}")),
                    Err(e) => warn!(attempt, max_attempts, reason = %e, "AMFI payload validation warning; retrying"),
                },
                Err(e) if attempt >= max_attempts => return Err(format!("Failed reading body after {attempt} attempts: {e}")),
                Err(_) => {}
            },
            Ok(resp) if attempt >= max_attempts => return Err(format!("HTTP {} from AMFI after {attempt} attempts", resp.status())),
            Ok(resp) => warn!(status = %resp.status(), attempt, max_attempts, "HTTP error from AMFI; retrying"),
            Err(e) if attempt >= max_attempts => return Err(format!("Network error from AMFI after {attempt} attempts: {e}")),
            Err(e) => warn!(error = %e, attempt, max_attempts, "Network error from AMFI; retrying"),
        }
        sleep(Duration::from_secs(backoff_base * (1_u64 << (attempt - 1)))).await;
        attempt += 1;
    }
}
