//! Deterministic CAMS detailed-CAS orchestration on positioned PDFium lines.
//! Adapted from the state/region and reconciliation concepts of
//! codereverser/casparser v1.5.0 (MIT). No silent financial corrections.
use crate::parsers::cams_rows::{RowIssue, TransactionRow, assign_cells, detect_txn_columns};
use crate::parsers::classify::TransactionType;
use crate::parsers::classify::{get_parsed_scheme_name, get_transaction_type};
use crate::parsers::extract::{Page, extract_pages};
use chrono::NaiveDate;
use regex::Regex;
use rust_decimal::Decimal;
use std::str::FromStr;

#[derive(Debug, Clone)]
pub struct Scheme {
    pub folio: String,
    pub isin: String,
    pub name: String,
    pub opening: Option<Decimal>,
    pub closing: Option<Decimal>,
    pub calculated: Option<Decimal>,
    pub transactions: Vec<TransactionRow>,
}
#[derive(Debug, Default)]
pub struct CasReport {
    pub schemes: Vec<Scheme>,
    pub issues: Vec<RowIssue>,
}
fn number(s: &str) -> Option<Decimal> {
    let neg = s.trim().starts_with('(') || s.trim().starts_with('-');
    let v = s
        .trim()
        .trim_start_matches(['(', '-'])
        .trim_end_matches(')')
        .replace(",", "");
    Decimal::from_str(&v).ok().map(|d| if neg { -d } else { d })
}
fn extract_value(s: &str, pattern: &str) -> Option<Decimal> {
    let re = Regex::new(pattern).ok()?;
    re.captures(s).and_then(|c| number(&c[1]))
}
fn date_from(s: &str) -> Option<String> {
    let re = Regex::new(r"(?i)^\s*(\d{1,2})[-\s]+([A-Za-z]{3})[-\s]+(\d{4})\s*$").ok()?;
    let c = re.captures(s)?;
    let raw = format!("{}-{}-{}", &c[1], &c[2], &c[3]);
    NaiveDate::parse_from_str(&raw, "%d-%b-%Y")
        .ok()
        .map(|d| d.format("%d-%b-%Y").to_string())
}
fn charge_type(desc: &str) -> Option<TransactionType> {
    let d = desc.to_ascii_lowercase();
    if d.contains("stamp duty") {
        Some(TransactionType::STAMP_DUTY_TAX)
    } else if d.contains("stt") {
        Some(TransactionType::STT_TAX)
    } else if d.contains("tds") {
        Some(TransactionType::TDS_TAX)
    } else {
        None
    }
}

fn finish(report: &mut CasReport, active: &mut Option<Scheme>, page: usize) {
    if let Some(mut s) = active.take() {
        let calculated = s.opening.and_then(|open| {
            s.transactions
                .iter()
                .try_fold(open, |acc, t| t.units.map(|u| acc + u))
        });
        s.calculated = calculated;
        if s.transactions.is_empty() {
            report.issues.push(RowIssue {
                page,
                message: "scheme has no parsed transactions".into(),
                text: s.name.clone(),
            });
        }
        if s.isin.is_empty() {
            report.issues.push(RowIssue {
                page,
                message: "missing ISIN".into(),
                text: s.name.clone(),
            });
        }
        if let (Some(expected), Some(actual)) = (s.closing, calculated) {
            if (expected - actual).abs() > Decimal::new(11, 4) {
                report.issues.push(RowIssue {
                    page,
                    message: format!(
                        "closing units mismatch: CAS {expected}, reconstructed {actual}"
                    ),
                    text: s.name.clone(),
                });
            }
        } else {
            report.issues.push(RowIssue {
                page,
                message: "missing opening/closing balance".into(),
                text: s.name.clone(),
            });
        }
        report.schemes.push(s);
    }
}
/// Parse one CAMS detailed CAS from PDFium positioned lines.
/// Reports unresolved rows and discrepancies; callers must reject imports
/// if `issues` is nonempty. Does not infer holdings from valuation NAV.
pub fn parse_cams_pdf(bytes: &[u8], password: Option<&str>) -> Result<CasReport, String> {
    let pages = extract_pages(bytes, password)?;
    Ok(parse_cams_pages(&pages))
}
pub fn parse_cams_pages(pages: &[Page]) -> CasReport {
    let folio_re = Regex::new(r"(?i)Folio\s+No\s*:\s*([0-9]+(?:\s*/\s*[0-9]+)?)").unwrap();
    let isin_re = Regex::new(r"\b(INF[A-Z0-9]{9})\b").unwrap();
    let scheme_re = Regex::new(r"^([A-Z0-9]+)-(.+?)\s+-\s+(?:ISIN|Registrar)\s*:").unwrap();
    let mut report = CasReport::default();
    let mut folio = String::new();
    let mut active: Option<Scheme> = None;
    let mut columns = None;
    for page in pages {
        let lines = &page.lines;
        let mut i = 0;
        while i < lines.len() {
            let text = lines[i].text();
            if let Some(c) = folio_re.captures(&text) {
                finish(&mut report, &mut active, page.number);
                folio = c[1].trim().to_string();
                columns = None;
                i += 1;
                continue;
            }
            if let Some(c) = scheme_re.captures(&text) {
                finish(&mut report, &mut active, page.number);
                active = Some(Scheme {
                    folio: folio.clone(),
                    isin: isin_re
                        .captures(&text)
                        .map(|m| m[1].into())
                        .unwrap_or_default(),
                    name: get_parsed_scheme_name(c[2].trim()),
                    opening: None,
                    closing: None,
                    calculated: None,
                    transactions: vec![],
                });
                columns = None;
                i += 1;
                continue;
            }
            if let Some(s) = active.as_mut() {
                if s.isin.is_empty() {
                    if let Some(c) = isin_re.captures(&text) {
                        s.isin = c[1].into();
                    }
                }
                if text.contains("Opening Unit Balance") {
                    s.opening = extract_value(
                        &text,
                        r"(?i)Opening\s+Unit\s+Balance\s*:\s*([\d,]+(?:\.\d+)?)",
                    );
                    i += 1;
                    continue;
                }
                if text.contains("Closing Unit Balance") {
                    s.closing = extract_value(
                        &text,
                        r"(?i)Closing\s+Unit\s+Balance\s*:\s*([\d,]+(?:\.\d+)?)",
                    );
                    columns = None;
                    i += 1;
                    continue;
                }
            }
            if let Some((start, end, cols)) = detect_txn_columns(lines, i) {
                if start == i {
                    columns = Some(cols);
                    i = end + 1;
                    continue;
                }
            }
            if let (Some(s), Some(cols)) = (active.as_mut(), columns.as_ref()) {
                let cells = assign_cells(&lines[i], cols);
                if let Some(date) = cells.get("Date").and_then(|v| date_from(v)) {
                    let desc = cells.get("Transaction").cloned().unwrap_or_default();
                    let units = cells.get("Units").and_then(|v| number(v));
                    let (kind, rate) = get_transaction_type(&desc, units);
                    if let Some(fee_kind) = charge_type(&desc) {
                        if units.is_none() || units == Some(Decimal::ZERO) {
                            if let Some(value) = cells.get("Amount").and_then(|v| number(v)) {
                                let parent = s.transactions.iter_mut().rev().find(|t| {
                                    t.date == date && t.units.is_some_and(|u| u != Decimal::ZERO)
                                });
                                if let Some(parent) = parent {
                                    match fee_kind {
                                        TransactionType::STAMP_DUTY_TAX => {
                                            parent.stamp_duty += value.abs()
                                        }
                                        TransactionType::STT_TAX => parent.stt += value.abs(),
                                        TransactionType::TDS_TAX => parent.tds += value.abs(),
                                        _ => {}
                                    }
                                } else {
                                    report.issues.push(RowIssue {
                                        page: page.number,
                                        message: "statutory charge without same-date parent".into(),
                                        text: text.clone(),
                                    });
                                }
                            } else {
                                report.issues.push(RowIssue {
                                    page: page.number,
                                    message: "statutory charge missing amount".into(),
                                    text: text.clone(),
                                });
                            }
                            i += 1;
                            continue;
                        }
                    }
                    if units.is_none() {
                        report.issues.push(RowIssue {
                            page: page.number,
                            message: "dated row missing units".into(),
                            text: text.clone(),
                        });
                        i += 1;
                        continue;
                    }
                    let row = TransactionRow {
                        page: page.number,
                        date,
                        description: desc,
                        amount: cells.get("Amount").and_then(|v| number(v)),
                        units,
                        nav: cells
                            .get("Price")
                            .or_else(|| cells.get("NAV"))
                            .and_then(|v| number(v)),
                        balance: cells.get("Unit Balance").and_then(|v| number(v)),
                        transaction_type: kind,
                        dividend_rate: rate,
                        stamp_duty: Decimal::ZERO,
                        stt: Decimal::ZERO,
                        tds: Decimal::ZERO,
                    };
                    if let (Some(prev), Some(u), Some(bal)) = (
                        s.transactions
                            .iter()
                            .rev()
                            .find_map(|t| t.balance)
                            .or(s.opening),
                        row.units,
                        row.balance,
                    ) {
                        if (prev + u - bal).abs() > Decimal::new(11, 4) {
                            report.issues.push(RowIssue {
                                page: page.number,
                                message: format!("running units mismatch: {prev}+{u}!={bal}"),
                                text: text.clone(),
                            });
                        }
                    }
                    s.transactions.push(row);
                } else if cells.len() == 1 && cells.contains_key("Transaction") {
                    if let Some(last) = s.transactions.last_mut() {
                        last.description.push(' ');
                        last.description.push_str(&cells["Transaction"]);
                        let (kind, rate) = get_transaction_type(&last.description, last.units);
                        last.transaction_type = kind;
                        last.dividend_rate = rate;
                    }
                } else if cells.contains_key("Units") || cells.contains_key("Amount") {
                    report.issues.push(RowIssue {
                        page: page.number,
                        message: "unrecognized numeric row".into(),
                        text,
                    });
                }
            }
            i += 1;
        }
    }
    finish(
        &mut report,
        &mut active,
        pages.last().map(|p| p.number).unwrap_or(0),
    );
    report
}
