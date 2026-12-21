//! CAMS CAS parser. Dependencies: chrono = "0.4", regex = "1"
//! Requires Poppler `pdftotext` in PATH.
//! Uses crate::models::transaction::Transaction with the fields in the original question.
use crate::models::transaction::Transaction;
use chrono::NaiveDate;
use regex::Regex;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct ParseWarning {
    pub line: usize,
    pub message: String,
    pub text: String,
}
#[derive(Debug)]
pub struct ParseReport {
    pub transactions: Vec<Transaction>,
    pub warnings: Vec<ParseWarning>,
    pub schemes: Vec<SchemeAudit>,
}
#[derive(Debug, Clone)]
pub struct SchemeAudit {
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub opening_units: Option<f64>,
    pub closing_units: Option<f64>,
    pub parsed_closing_units: Option<f64>,
    pub transaction_count: usize,
}
fn regex(s: &str) -> Regex {
    Regex::new(s).expect("invalid built-in regex")
}
fn number(s: &str) -> Result<f64, String> {
    let s = s.trim();
    let neg = s.starts_with('(') && s.ends_with(')');
    let stripped = s
        .trim_start_matches('(')
        .trim_end_matches(')')
        .replace(',', "");
    if stripped.is_empty() {
        return Err("empty number".into());
    }
    let v: f64 = stripped
        .parse()
        .map_err(|_| format!("invalid number: {s}"))?;
    if !v.is_finite() {
        return Err("non-finite number".into());
    }
    Ok(if neg { -v } else { v })
}
fn date(s: &str) -> Result<String, String> {
    NaiveDate::parse_from_str(s, "%d-%b-%Y")
        .map(|d| d.format("%Y-%m-%d").to_string())
        .map_err(|e| format!("invalid date {s}: {e}"))
}
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
fn classify(desc: &str, units: f64) -> String {
    let d = desc.to_ascii_lowercase();
    if d.contains("switch") || d.contains("transfer") || d.contains("stp") {
        if units < 0.0 {
            "Switch-Out"
        } else {
            "Switch-In"
        }
        .into()
    } else if units < 0.0
        || d.contains("redemption")
        || d.contains("repurchase")
        || d.contains("withdrawal")
        || d.contains("swp")
    {
        "Redemption".into()
    } else if d.contains("sip") || d.contains("systematic") || d.contains("sys. investment") {
        "SIP".into()
    } else {
        "Purchase".into()
    }
}
fn warn(w: &mut Vec<ParseWarning>, line: usize, text: &str, message: impl Into<String>) {
    w.push(ParseWarning {
        line,
        message: message.into(),
        text: text.to_owned(),
    });
}
fn finish(
    audit: &mut Option<SchemeAudit>,
    report: &mut ParseReport,
    last_balance: Option<f64>,
    line: usize,
) {
    if let Some(mut a) = audit.take() {
        a.parsed_closing_units = last_balance;
        if a.isin.is_empty() {
            warn(
                &mut report.warnings,
                line,
                &a.fund_name,
                "scheme without recognized ISIN",
            );
        }
        if let (Some(expected), Some(actual)) = (a.closing_units, last_balance) {
            if (expected - actual).abs() > 0.0011 {
                warn(
                    &mut report.warnings,
                    line,
                    &a.fund_name,
                    format!(
                        "closing units mismatch: CAS {expected:.3}, last transaction {actual:.3}"
                    ),
                );
            }
        }
        report.schemes.push(a);
    }
}

/// Extracts text using the same Poppler layout mode as the original implementation.
pub fn parse_cams_pdf_report(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Result<ParseReport, String> {
    let mut cmd = Command::new("pdftotext");
    cmd.arg("-layout");
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        cmd.arg("-upw").arg(p);
    }
    let mut child = cmd
        .arg("-")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("pdftotext launch failed: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("missing pdftotext stdin")?
        .write_all(pdf_bytes)
        .map_err(|e| format!("PDF write failed: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("pdftotext failed: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "pdftotext: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8(out.stdout).map_err(|e| format!("PDF text encoding: {e}"))?;
    parse_cams_text_report(&text)
}

/// Strict entry point: refuses to return potentially incomplete financial data.
pub fn parse_cams_pdf(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Result<Vec<Transaction>, String> {
    let report = parse_cams_pdf_report(pdf_bytes, password)?;
    if !report.warnings.is_empty() {
        return Err(format!(
            "CAMS parse requires review: {} warnings; first: line {}: {} [{}]",
            report.warnings.len(),
            report.warnings[0].line,
            report.warnings[0].message,
            report.warnings[0].text
        ));
    }
    Ok(report.transactions)
}

pub fn parse_cams_text_report(text: &str) -> Result<ParseReport, String> {
    let folio_re = regex(r"(?i)^Folio\s*No\s*:\s*([0-9A-Za-z]+(?:\s*/\s*[0-9A-Za-z]+)?)");
    let isin_re = regex(r"\b(INF[A-Z0-9]{9})\b");
    let header_re = regex(r"^([A-Za-z0-9]+)-(.+?)\s+-\s+(?:ISIN\s*:|Registrar\s*:)");
    let standalone_isin_re = regex(r"(?i)^ISIN\s*:");
    let opening_re = regex(r"(?i)Opening\s+Unit\s+Balance\s*:\s*([\d,]+(?:\.\d+)?)");
    let closing_re = regex(r"(?i)Closing\s+Unit\s+Balance\s*:\s*([\d,]+(?:\.\d+)?)");
    let dated_re = regex(r"^(\d{2}-[A-Za-z]{3}-\d{4})\s+(.+)$");
    // Right-hand financial columns; amount and units may be parenthesized.
    let tx_re = regex(
        r"^(.+?)\s+([\(]?[\d,]+\.\d+[\)]?)\s+([\(]?[\d,]+\.\d+[\)]?)\s+([\d,]+\.\d+)\s+([\d,]+\.\d+)\s*$",
    );
    let fee_re = regex(r"^\*{2,}\s*(.+?)\s*\*{2,}\s+([\(]?[\d,]+(?:\.\d+)?[\)]?)\s*$");
    let mut report = ParseReport {
        transactions: vec![],
        warnings: vec![],
        schemes: vec![],
    };
    let mut folio = String::new();
    let mut audit: Option<SchemeAudit> = None;
    let mut last_balance: Option<f64> = None;
    let mut previous_balance: Option<f64> = None;
    let mut last_tx_index: Option<usize> = None;
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(c) = folio_re.captures(line) {
            finish(&mut audit, &mut report, last_balance, line_no);
            folio = c[1].trim().to_string();
            last_balance = None;
            previous_balance = None;
            last_tx_index = None;
            continue;
        }
        if let Some(c) = header_re.captures(line) {
            finish(&mut audit, &mut report, last_balance, line_no);
            let name = c[2].trim().to_string();
            let isin = isin_re
                .captures(line)
                .map(|m| m[1].to_string())
                .unwrap_or_default();
            audit = Some(SchemeAudit {
                folio: folio.clone(),
                isin,
                fund_name: name,
                opening_units: None,
                closing_units: None,
                parsed_closing_units: None,
                transaction_count: 0,
            });
            last_balance = None;
            previous_balance = None;
            last_tx_index = None;
            continue;
        }
        if standalone_isin_re.is_match(line) {
            if let Some(a) = audit.as_mut() {
                if let Some(c) = isin_re.captures(line) {
                    a.isin = c[1].to_string();
                } else {
                    warn(
                        &mut report.warnings,
                        line_no,
                        line,
                        "ISIN label without valid identifier",
                    );
                }
            } else {
                warn(
                    &mut report.warnings,
                    line_no,
                    line,
                    "ISIN outside scheme header",
                );
            }
            continue;
        }
        if let Some(c) = opening_re.captures(line) {
            if let Some(a) = audit.as_mut() {
                let v = number(&c[1])?;
                a.opening_units = Some(v);
                previous_balance = Some(v);
            }
            continue;
        }
        if let Some(c) = closing_re.captures(line) {
            if let Some(a) = audit.as_mut() {
                a.closing_units = Some(number(&c[1])?);
            }
            continue;
        }
        if let Some(c) = dated_re.captures(line) {
            let tx_date = date(&c[1])?;
            let rest = c[2].trim();
            if let Some(fee) = fee_re.captures(rest) {
                let label = fee[1].to_ascii_lowercase();
                if label.contains("stamp duty") || label.contains("stt paid") {
                    let value = number(&fee[2])?.abs();
                    if let Some(i) = last_tx_index {
                        let t = &mut report.transactions[i];
                        if t.tx_date == tx_date
                            && audit
                                .as_ref()
                                .is_some_and(|a| a.isin == t.isin && a.folio == t.folio)
                        {
                            if label.contains("stamp duty") {
                                t.stamp_duty = round2(t.stamp_duty + value);
                                t.gross_amount = round2(t.net_amount + t.stamp_duty);
                            } else {
                                t.stt = round2(t.stt + value);
                                let v = (t.gross_amount.abs() - t.stt).max(0.0);
                                t.net_amount = if t.gross_amount < 0.0 {
                                    -round2(v)
                                } else {
                                    round2(v)
                                };
                            }
                        } else {
                            warn(
                                &mut report.warnings,
                                line_no,
                                line,
                                "fee not adjacent to matching transaction",
                            );
                        }
                    } else {
                        warn(
                            &mut report.warnings,
                            line_no,
                            line,
                            "fee without preceding transaction",
                        );
                    }
                }
                continue;
            }
            if rest.starts_with("***") {
                continue;
            } // Nonfinancial events: SIP registered/terminated etc.
            if let Some(c) = tx_re.captures(rest) {
                let Some(a) = audit.as_mut() else {
                    warn(
                        &mut report.warnings,
                        line_no,
                        line,
                        "transaction outside scheme",
                    );
                    continue;
                };
                if a.isin.is_empty() {
                    warn(
                        &mut report.warnings,
                        line_no,
                        line,
                        "transaction without ISIN",
                    );
                    continue;
                }
                let description = c[1].trim().to_string();
                let amount = number(&c[2])?;
                let units = number(&c[3])?;
                let nav = number(&c[4])?;
                let balance = number(&c[5])?;
                if let Some(prev) = previous_balance {
                    if (prev + units - balance).abs() > 0.0011 {
                        warn(
                            &mut report.warnings,
                            line_no,
                            line,
                            format!(
                                "unit movement mismatch: previous {prev:.3} + {units:.3} != {balance:.3}"
                            ),
                        );
                    }
                }
                previous_balance = Some(balance);
                last_balance = Some(balance);
                let tx_type = classify(&description, units);
                report.transactions.push(Transaction {
                    folio: folio.clone(),
                    isin: a.isin.clone(),
                    fund_name: a.fund_name.clone(),
                    tx_date,
                    tx_type,
                    description,
                    units,
                    nav,
                    gross_amount: amount,
                    stamp_duty: 0.0,
                    stt: 0.0,
                    net_amount: amount,
                    balance_units: Some(balance),
                });
                last_tx_index = Some(report.transactions.len() - 1);
                a.transaction_count += 1;
            } else {
                warn(
                    &mut report.warnings,
                    line_no,
                    line,
                    "unrecognized dated row (possible missed transaction)",
                );
            }
        }
    }
    finish(&mut audit, &mut report, last_balance, text.lines().count());
    if report.transactions.is_empty() {
        return Err("no transactions recognized".into());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standalone_isin_and_fee() {
        let text = "Folio No: 1018670356   PAN: REDACTED\nB92Z-Aditya Birla Sun Life Large Cap Fund -Growth-Direct Plan (Non-Demat) - Registrar : CAMS\nISIN: INF209K01YY7(Advisor: DIRECT)\nOpening Unit Balance: 0.000\n26-Dec-2018   Switch-In - From ABSL Frontline Equity Fund -Grow - via Internet    10,667.90    47.297    225.55    47.297\nClosing Unit Balance: 47.297\n";
        let r = parse_cams_text_report(text).unwrap();
        assert_eq!(r.transactions.len(), 1);
        assert_eq!(r.transactions[0].isin, "INF209K01YY7");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }
}
