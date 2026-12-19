use std::io::Write;
use std::process::{Command, Stdio};

use chrono::NaiveDate;
use regex::Regex;

use crate::models::transaction::Transaction;

/// Unlocks and extracts layout-preserved text from a CAMS PDF using `pdftotext`
/// entirely in memory via stdin/stdout, then parses each transaction row.
pub fn parse_cams_pdf(pdf_bytes: &[u8], password: Option<&str>) -> Result<Vec<Transaction>, String> {
    // 1. Configure `pdftotext`:
    //    `-layout` keeps table columns aligned on single lines
    //    `-` (first) reads PDF bytes from stdin
    //    `-` (second) writes extracted text to stdout
    let mut cmd = Command::new("pdftotext");
    cmd.arg("-layout");

    if let Some(pwd) = password
        && !pwd.is_empty()
    {
        cmd.arg("-upw").arg(pwd);
    }

    cmd.arg("-")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // 2. Spawn `pdftotext` and stream the PDF bytes into its stdin
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start pdftotext (is poppler-utils installed?): {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(pdf_bytes)
            .map_err(|e| format!("Failed to send PDF bytes to pdftotext: {}", e))?;
    }

    // 3. Collect the extracted text output
    let output = child
        .wait_with_output()
        .map_err(|e| format!("pdftotext execution failed: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("pdftotext error (check password): {}", stderr.trim()));
    }

    let full_text = String::from_utf8_lossy(&output.stdout);

    // Temporary: print the first 2,000 characters so we can verify exact column layout
    println!(
        "--- EXTRACTED PDF SAMPLE ---\n{}",
        full_text.chars().take(2000).collect::<String>()
    );

    if full_text.trim().is_empty() {
        return Err("No readable text found inside the PDF".to_string());
    }

    // 4. Parse the extracted text into Transaction structs
    parse_cams_text(&full_text)
}



/// Helper function that reads extracted CAMS CAS text line-by-line.
/// Separating text parsing from PDF decryption makes it very easy to test!
fn parse_cams_text(text: &str) -> Result<Vec<Transaction>, String> {
    let mut transactions: Vec<Transaction> = Vec::new();

    // State variables to remember which Folio & Fund we are currently reading
    // as we scan down the page.
    let mut current_folio = String::new();
    let mut current_isin = String::new();
    let mut current_fund_name = String::new();

    // --- REGEX PATTERNS FOR CAMS CAS FORMAT ---

    // Matches: "Folio No: 11517224 / 19" or "Folio No : 12345678"
    let folio_re = Regex::new(r"(?i)Folio\s*No\s*:\s*([0-9A-Za-z/\s-]+?)(?:\s{2,}|PAN|KYC|$)")
        .expect("Invalid folio regex");

    // Matches scheme header lines containing an ISIN, e.g.:
    // "B92Z-HDFC Mid-Cap Opportunities Fund - Direct Plan - Growth Option - ISIN: INF179K01XQ0"
    let scheme_isin_re = Regex::new(r"^(?:[A-Z0-9]+-)?(.+?)\s*-\s*ISIN\s*:\s*(INF[A-Z0-9]{9})")
        .expect("Invalid ISIN regex");

    // Matches a standard CAMS transaction row:
    // Date (DD-MMM-YYYY) | Description | Amount | Units | Price(NAV) | Unit Balance
    // Note: Negative numbers in CAMS are often wrapped in parentheses like `(5,000.00)`
    let tx_re = Regex::new(
        r"^(\d{2}-[A-Za-z]{3}-\d{4})\s+(.+?)\s+(\(?[\d,]+\.\d+\)?)\s+(\(?[\d,]+\.\d+\)?)\s+([\d,]+\.\d+)\s+([\d,]+\.\d+)$"
    )
    .expect("Invalid transaction regex");

    // Scan every line from top to bottom
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        // Check if this line declares a new Folio number
        if let Some(caps) = folio_re.captures(line) {
            current_folio = caps[1].trim().to_string();
            continue;
        }

        // Check if this line declares a new Mutual Fund Scheme & ISIN
        if let Some(caps) = scheme_isin_re.captures(line) {
            current_fund_name = caps[1].trim().to_string();
            current_isin = caps[2].trim().to_string();
            continue;
        }

        // Skip administrative lines (Stamp Duty, STT, Address updates, Valuation lines)
        let lower = line.to_lowercase();
        if lower.contains("stamp duty")
            || lower.contains("stt paid")
            || lower.contains("opening unit balance")
            || lower.contains("closing unit balance")
            || lower.contains("nav on")
        {
            continue;
        }

        // Check if this line is a financial transaction (Purchase, SIP, Redemption, Switch)
        if let Some(caps) = tx_re.captures(line) {
            // Only record if we already captured an ISIN above this line
            if current_isin.is_empty() {
                continue;
            }

            let raw_date = &caps[1];        // e.g., "18-Nov-2024"
            let description = caps[2].trim(); // e.g., "Systematic Investment (18)"
            let amount = parse_cams_number(&caps[3]);
            let units = parse_cams_number(&caps[4]);
            let nav = parse_cams_number(&caps[5]);
            let balance_units = Some(parse_cams_number(&caps[6]));

            // Convert "18-Nov-2024" -> "2024-11-18" (ISO format sorts properly in SQLite!)
            let iso_date = convert_cams_date(raw_date).unwrap_or_else(|| raw_date.to_string());

            // Classify the transaction type cleanly
            let tx_type = classify_tx_type(description, units);

            transactions.push(Transaction {
                folio: current_folio.clone(),
                isin: current_isin.clone(),
                fund_name: current_fund_name.clone(),
                tx_date: iso_date,
                tx_type,
                units,
                nav,
                amount,
                balance_units,
            });
        }
    }

    Ok(transactions)
}

/// Converts CAMS numbers like "1,25,000.50" or "(5,000.00)" into Rust `f64` decimals.
/// Parentheses `(100.00)` in financial statements mean negative numbers (`-100.00`).
fn parse_cams_number(raw: &str) -> f64 {
    let trimmed = raw.trim();
    let is_negative = trimmed.starts_with('(') && trimmed.ends_with(')');

    // Strip parentheses and commas so "1,25,000.50" becomes "125000.50"
    let cleaned: String = trimmed
        .chars()
        .filter(|c| *c != '(' && *c != ')' && *c != ',')
        .collect();

    let value: f64 = cleaned.parse().unwrap_or(0.0);
    if is_negative { -value } else { value }
}

/// Converts CAMS date format ("18-Nov-2024") into ISO SQLite format ("2024-11-18").
fn convert_cams_date(raw_date: &str) -> Option<String> {
    NaiveDate::parse_from_str(raw_date, "%d-%b-%Y")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// Turns verbose CAMS descriptions into clean tags ("SIP", "Purchase", "Redemption", "Switch")
fn classify_tx_type(desc: &str, units: f64) -> String {
    let d = desc.to_lowercase();
    if d.contains("systematic") || d.contains("sip") {
        "SIP".to_string()
    } else if d.contains("redemption") || d.contains("repurchase") {
        "Redemption".to_string()
    } else if d.contains("switch") {
        if units >= 0.0 {
            "Switch-In".to_string()
        } else {
            "Switch-Out".to_string()
        }
    } else if units >= 0.0 {
        "Purchase".to_string()
    } else {
        "Redemption".to_string()
    }
}

// `#[cfg(test)]` tells Rust: "Only compile and run this block when I run `cargo test`."
// It will NOT be included in your final Docker binary.
#[cfg(test)]
mod tests {
    // `use super::*;` imports `parse_cams_pdf` from the file above
    use super::*;
    use std::fs;

    #[test]
    fn test_real_cams_pdf() {
        // 1. Read the PDF file from your local `data/` folder
        let pdf_bytes = fs::read("data/sample_cams.pdf")
            .expect("Could not find data/sample_cams.pdf — check the file name!");

        // 2. Put your CAMS PDF password inside Some("..."), or use None if not password-protected
        let password = Some("N@v111111");

        // 3. Call your parser function!
        match parse_cams_pdf(&pdf_bytes, password) {
            Ok(txs) => {
                println!("SUCCESS! Parsed {} transactions.", txs.len());

                // Print the first 5 parsed transactions so you can verify every column
                for tx in txs.iter().take(5) {
                    println!("{:?}", tx);
                }
            }
            Err(err) => {
                // `panic!` makes the test fail and prints the exact error message
                panic!("Parser failed: {}", err);
            }
        }
    }
}
