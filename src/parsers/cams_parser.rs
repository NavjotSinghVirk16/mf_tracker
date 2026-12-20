use std::io::Write;
use std::process::{Command, Stdio};

use chrono::NaiveDate;
use regex::Regex;

use crate::models::transaction::Transaction;

/// Unlocks and extracts layout-preserved text from a CAMS PDF using `pdftotext`
/// entirely in memory via stdin/stdout, then parses each transaction row.
pub fn parse_cams_pdf(pdf_bytes: &[u8], password: Option<&str>) -> Result<Vec<Transaction>, String> {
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

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start pdftotext (is poppler-utils installed?): {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(pdf_bytes)
            .map_err(|e| format!("Failed to send PDF bytes to pdftotext: {}", e))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("pdftotext execution failed: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("pdftotext error (check password): {}", stderr.trim()));
    }

    let full_text = String::from_utf8_lossy(&output.stdout);

    if full_text.trim().is_empty() {
        return Err("No readable text found inside the PDF".to_string());
    }

    parse_cams_text(&full_text)
}

/// Helper function that reads extracted CAMS CAS text line-by-line, pairing statutory
/// charge rows (`*** Stamp Duty ***`, `*** STT Paid ***`) with their parent transaction.
fn parse_cams_text(text: &str) -> Result<Vec<Transaction>, String> {
    let mut transactions: Vec<Transaction> = Vec::new();

    let mut current_folio = String::new();
    let mut current_isin = String::new();
    let mut current_fund_name = String::new();

    // Matches: "Folio No: 11517224 / 19" or "Folio No : 12345678"
    let folio_re = Regex::new(r"(?i)Folio\s*No\s*:\s*([0-9A-Za-z/\s-]+?)(?:\s{2,}|PAN|KYC|$)")
        .expect("Invalid folio regex");

    // Matches scheme header lines containing an ISIN, e.g.:
    // "B92Z-HDFC Mid-Cap Opportunities Fund - Direct Plan - Growth Option - ISIN: INF179K01XQ0"
    let scheme_isin_re = Regex::new(r"^(?:[A-Z0-9]+-)?(.+?)\s*-\s*ISIN\s*:\s*(INF[A-Z0-9]{9})")
        .expect("Invalid ISIN regex");

    // Matches a standard CAMS transaction row:
    // Date (DD-MMM-YYYY) | Description | Amount | Units | Price(NAV) | Unit Balance
    let tx_re = Regex::new(
        r"^(\d{2}-[A-Za-z]{3}-\d{4})\s+(.+?)\s+(\(?[\d,]+\.\d+\)?)\s+(\(?[\d,]+\.\d+\)?)\s+([\d,]+\.\d+)\s+([\d,]+\.\d+)$",
    )
    .expect("Invalid transaction regex");

    // Matches statutory fee/tax sub-rows in CAMS CAS:
    // e.g. "18-Nov-2024   *** Stamp Duty ***   0.25" or "18-Nov-2024   *** STT Paid ***   (1.00)"
    let fee_re = Regex::new(
        r"^(\d{2}-[A-Za-z]{3}-\d{4})\s+\*{2,}\s*(.+?)\s*\*{2,}\s+(\(?[\d,]+\.\d+\)?)$",
    )
    .expect("Invalid fee regex");

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(caps) = folio_re.captures(line) {
            current_folio = caps[1].trim().to_string();
            continue;
        }

        if let Some(caps) = scheme_isin_re.captures(line) {
            current_fund_name = caps[1].trim().to_string();
            current_isin = caps[2].trim().to_string();
            continue;
        }

        let lower = line.to_lowercase();
        if lower.contains("opening unit balance")
            || lower.contains("closing unit balance")
            || lower.contains("nav on")
        {
            continue;
        }

        // Handle statutory sub-rows (Stamp Duty / STT Paid) and attach them to the preceding transaction
        if lower.contains("stamp duty") || lower.contains("stt paid") {
            if let Some(caps) = fee_re.captures(line) {
                let fee_date = convert_cams_date(&caps[1]).unwrap_or_else(|| caps[1].to_string());
                let fee_label = caps[2].to_lowercase();
                let fee_val = parse_cams_number(&caps[3]).abs();

                if let Some(prev_tx) = transactions.last_mut()
                    && prev_tx.folio == current_folio
                    && prev_tx.isin == current_isin
                    && prev_tx.tx_date == fee_date
                {
                    if fee_label.contains("stamp duty") {
                        prev_tx.stamp_duty = round2(prev_tx.stamp_duty + fee_val);
                        // In CAMS, purchase row amount is Net deployed into units (Units * NAV).
                        // Gross amount debited from bank = Net amount + Stamp Duty.
                        prev_tx.gross_amount = round2(prev_tx.net_amount + prev_tx.stamp_duty);
                    } else if fee_label.contains("stt") {
                        prev_tx.stt = round2(prev_tx.stt + fee_val);
                        // In CAMS, redemption row amount is Gross proceeds (Units * NAV).
                        // Net amount credited to bank = Gross amount - STT.
                        let net_mag = (prev_tx.gross_amount.abs() - prev_tx.stt).max(0.0);
                        prev_tx.net_amount = if prev_tx.gross_amount < 0.0 {
                            -round2(net_mag)
                        } else {
                            round2(net_mag)
                        };
                    }
                }
            }
            continue;
        }

        // Standard financial transaction row
        if let Some(caps) = tx_re.captures(line) {
            if current_isin.is_empty() {
                continue;
            }

            let raw_date = &caps[1];
            let description = caps[2].trim().to_string();
            let row_amount = parse_cams_number(&caps[3]);
            let units = parse_cams_number(&caps[4]);
            let nav = parse_cams_number(&caps[5]);
            let balance_units = Some(parse_cams_number(&caps[6]));

            let iso_date = convert_cams_date(raw_date).unwrap_or_else(|| raw_date.to_string());
            let tx_type = classify_tx_type(&description, units);

            // Initially gross_amount == net_amount == row_amount; subsequent Stamp Duty / STT
            // sub-rows on the same date will adjust gross_amount or net_amount accordingly.
            transactions.push(Transaction {
                folio: current_folio.clone(),
                isin: current_isin.clone(),
                fund_name: current_fund_name.clone(),
                tx_date: iso_date,
                tx_type,
                description,
                units,
                nav,
                gross_amount: row_amount,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: row_amount,
                balance_units,
            });
        }
    }

    Ok(transactions)
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn parse_cams_number(raw: &str) -> f64 {
    let trimmed = raw.trim();
    let is_negative = trimmed.starts_with('(') && trimmed.ends_with(')');

    let cleaned: String = trimmed
        .chars()
        .filter(|c| *c != '(' && *c != ')' && *c != ',')
        .collect();

    let value: f64 = cleaned.parse().unwrap_or(0.0);
    if is_negative { -value } else { value }
}

fn convert_cams_date(raw_date: &str) -> Option<String> {
    NaiveDate::parse_from_str(raw_date, "%d-%b-%Y")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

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


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_parse_cams_text_stamp_duty_and_stt() {
        let sample_cas = "Folio No: 11517224 / 19   PAN: ABCDE1234F   KYC: OK
B92Z-HDFC Mid-Cap Opportunities Fund - Direct Plan - Growth Option - ISIN: INF179K01XQ0
18-Nov-2024   Systematic Investment (18)             4,999.75     25.1234   199.0077     25.1234
18-Nov-2024   *** Stamp Duty ***                         0.25
10-Dec-2024   Purchase                              19,999.00    100.0000   199.9900    125.1234
10-Dec-2024   *** Stamp Duty ***                         1.00
15-Jan-2025   Redemption                            (5,000.00)   (24.5098)  204.0000    100.6136
15-Jan-2025   *** STT Paid ***                          (0.05)
";

        let txs = parse_cams_text(sample_cas).expect("Failed parsing synthetic CAMS text");
        assert_eq!(txs.len(), 3, "Statutory fee lines must merge into parent transactions");

        // 1. SIP Purchase with Rs 0.25 Stamp Duty
        let sip = &txs[0];
        assert_eq!(sip.folio, "11517224 / 19");
        assert_eq!(sip.isin, "INF179K01XQ0");
        assert_eq!(sip.tx_date, "2024-11-18");
        assert_eq!(sip.tx_type, "SIP");
        assert!((sip.net_amount - 4999.75).abs() < 1e-6);
        assert!((sip.stamp_duty - 0.25).abs() < 1e-6);
        assert!((sip.gross_amount - 5000.00).abs() < 1e-6);
        assert!((sip.stt - 0.0).abs() < 1e-6);
        // Unit reconciliation check: net_amount ~= units * nav
        assert!(((sip.units * sip.nav) - sip.net_amount).abs() < 0.05);

        // 2. Lumpsum Purchase with Rs 1.00 Stamp Duty
        let lump = &txs[1];
        assert_eq!(lump.tx_type, "Purchase");
        assert!((lump.net_amount - 19999.00).abs() < 1e-6);
        assert!((lump.stamp_duty - 1.00).abs() < 1e-6);
        assert!((lump.gross_amount - 20000.00).abs() < 1e-6);

        // 3. Redemption with Rs 0.05 STT Paid
        let red = &txs[2];
        assert_eq!(red.tx_type, "Redemption");
        assert!((red.gross_amount - (-5000.00)).abs() < 1e-6);
        assert!((red.stt - 0.05).abs() < 1e-6);
        assert!((red.net_amount - (-4999.95)).abs() < 1e-6);
        assert!((red.stamp_duty - 0.0).abs() < 1e-6);
    }

    #[test]
    fn test_real_cams_pdf() {
        let Ok(pdf_bytes) = fs::read("data/sample_cams.pdf") else {
            println!("Skipping test_real_cams_pdf (data/sample_cams.pdf not found)");
            return;
        };

        let password = Some("N@v111111");

        match parse_cams_pdf(&pdf_bytes, password) {
            Ok(txs) => {
                println!("SUCCESS! Parsed {} transactions.", txs.len());
                for tx in txs.iter().take(5) {
                    println!(
                        "{} | {} | units={:.4} | gross={:.2} | stamp={:.2} | stt={:.2} | net={:.2}",
                        tx.tx_date,
                        tx.tx_type,
                        tx.units,
                        tx.gross_amount,
                        tx.stamp_duty,
                        tx.stt,
                        tx.net_amount
                    );
                }
            }
            Err(err) => {
                panic!("Parser failed: {}", err);
            }
        }
    }
}
