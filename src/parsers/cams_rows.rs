//! CAMS detailed transaction table reconstruction, adapted from the algorithms
//! in codereverser/casparser v1.5.0 parsers/cams_detailed.py (MIT).
//! Operates on positioned PDFium glyph lines from `extract`.
//! The folio/scheme state machine is not yet ported.
use crate::parsers::classify::{TransactionType, get_transaction_type};
use crate::parsers::extract::{Line, Page};
use regex::Regex;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

const HEADER_WINDOW_Y: f32 = 15.0;
const NUMERIC_ZONE_WIDTH: f32 = 55.0;
const CONTINUATION_MAX_GAP: f32 = 10.0;
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub label: String,
    pub x_lo: f32,
    pub x_hi: f32,
    pub right_aligned: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct TransactionRow {
    pub page: usize,
    pub date: String,
    pub description: String,
    pub amount: Option<Decimal>,
    pub units: Option<Decimal>,
    pub nav: Option<Decimal>,
    pub balance: Option<Decimal>,
    pub transaction_type: TransactionType,
    pub dividend_rate: Option<Decimal>,
    pub stamp_duty: Decimal,
    pub stt: Decimal,
    pub tds: Decimal,
}
#[derive(Debug, Clone, PartialEq)]
pub struct RowIssue {
    pub page: usize,
    pub message: String,
    pub text: String,
}
#[derive(Debug, Default)]
pub struct RowReport {
    pub rows: Vec<TransactionRow>,
    pub issues: Vec<RowIssue>,
}
#[derive(Clone)]
struct Word {
    text: String,
    x0: f32,
    x1: f32,
}
fn words_on_line(line: &Line, min_gap: f32) -> Vec<Word> {
    let mut chars = line.chars.clone();
    chars.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut words: Vec<Word> = Vec::new();
    for c in chars {
        if let Some(last) = words.last_mut() {
            if c.x0 - last.x1 <= min_gap {
                last.text.push(c.value);
                last.x1 = last.x1.max(c.x1);
                continue;
            }
        }
        words.push(Word {
            text: c.value.to_string(),
            x0: c.x0,
            x1: c.x1,
        });
    }
    words
}
fn header_label(s: &str) -> bool {
    matches!(
        s,
        "Date" | "Transaction" | "Amount" | "Units" | "Price" | "Unit" | "Balance" | "NAV"
    )
}
fn build_columns(words: &[Word]) -> Vec<Column> {
    let mut cols = Vec::new();
    for w in words {
        if w.text.eq_ignore_ascii_case("Unit Balance") || w.text.eq_ignore_ascii_case("UnitBalance")
        {
            cols.push(Column {
                label: "Unit Balance".into(),
                x_lo: w.x0,
                x_hi: w.x1,
                right_aligned: true,
            });
        } else if w.text == "Unit" {
            if let Some(b) = words.iter().find(|b| {
                b.text == "Balance" && (((b.x0 + b.x1) - (w.x0 + w.x1)) / 2.0).abs() < 30.0
            }) {
                cols.push(Column {
                    label: "Unit Balance".into(),
                    x_lo: w.x0.min(b.x0),
                    x_hi: w.x1.max(b.x1),
                    right_aligned: true,
                });
            }
        } else if matches!(
            w.text.as_str(),
            "Date" | "Transaction" | "Amount" | "Units" | "Price" | "NAV"
        ) {
            cols.push(Column {
                label: w.text.clone(),
                x_lo: w.x0,
                x_hi: w.x1,
                right_aligned: !matches!(w.text.as_str(), "Date" | "Transaction"),
            });
        }
    }
    cols.sort_by(|a, b| a.x_lo.total_cmp(&b.x_lo));
    cols.dedup_by(|a, b| a.label == b.label && (a.x_lo - b.x_lo).abs() < 5.0);
    cols
}
/// Detect a header across multiple physical baselines (CAMS and KFin templates).
pub fn detect_txn_columns(lines: &[Line], start: usize) -> Option<(usize, usize, Vec<Column>)> {
    for i in start..lines.len() {
        let mut words = Vec::new();
        let mut last = i;
        for j in i..lines.len() {
            if (lines[i].y - lines[j].y).abs() > HEADER_WINDOW_Y {
                break;
            }
            words.extend(words_on_line(&lines[j], 1.5));
            last = j;
        }
        let hits: BTreeSet<_> = words
            .iter()
            .filter(|w| header_label(&w.text))
            .map(|w| w.text.as_str())
            .collect();
        if hits.len() < 4 {
            continue;
        }
        let cols = build_columns(&words);
        if cols.iter().any(|c| c.label == "Date") && cols.iter().any(|c| c.label == "Transaction") {
            return Some((i, last, cols));
        }
    }
    None
}
/// Assign each glyph by x-midpoint into the appropriate column zone.
pub fn assign_cells(line: &Line, columns: &[Column]) -> BTreeMap<String, String> {
    let mut sorted = columns.to_vec();
    sorted.sort_by(|a, b| a.x_lo.total_cmp(&b.x_lo));
    let mut cells: BTreeMap<String, Vec<_>> = BTreeMap::new();
    for c in &line.chars {
        let x = (c.x0 + c.x1) / 2.0;
        for (i, col) in sorted.iter().enumerate() {
            let (lo, hi) = if col.right_aligned {
                (col.x_hi - NUMERIC_ZONE_WIDTH, col.x_hi + 3.0)
            } else {
                let hi = sorted
                    .get(i + 1)
                    .map(|next| {
                        if next.right_aligned {
                            next.x_hi - NUMERIC_ZONE_WIDTH
                        } else {
                            next.x_lo - 3.0
                        }
                    })
                    .unwrap_or(f32::INFINITY);
                (col.x_lo - 3.0, hi)
            };
            if x >= lo && x < hi {
                cells.entry(col.label.clone()).or_default().push(c.clone());
                break;
            }
        }
    }
    let mut result = BTreeMap::new();
    for (label, mut chars) in cells {
        chars.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut heights: Vec<f32> = chars.iter().map(|c| (c.y1 - c.y0).abs()).collect();
        heights.sort_by(|a, b| a.total_cmp(b));
        let gap = (0.6 * heights[heights.len() / 2]).max(1.5);
        let mut out = String::new();
        let mut prev = None;
        for c in chars {
            if prev.is_some_and(|x: f32| c.x0 - x > gap) {
                out.push(' ');
            }
            out.push(c.value);
            prev = Some(c.x1);
        }
        result.insert(label, out.trim().into());
    }
    result
}
fn decimal(s: Option<&String>) -> Option<Decimal> {
    let s = s?.trim();
    if s.is_empty() {
        return None;
    }
    let negative = s.starts_with('(') || s.starts_with('-');
    let cleaned = s
        .trim_start_matches(['(', '-'])
        .trim_end_matches(')')
        .replace(",", "");
    Decimal::from_str(&cleaned)
        .ok()
        .map(|v| if negative { -v } else { v })
}
fn continuation(cells: &BTreeMap<String, String>) -> Option<&str> {
    if cells.len() == 1 {
        cells
            .get("Transaction")
            .map(|s| s.as_str())
            .filter(|s| !s.trim().is_empty())
    } else {
        None
    }
}
fn parse_date(s: &str) -> Option<String> {
    let re = Regex::new(r"(?i)^\s*(\d{1,2})[-\s]+([A-Za-z]{3})[-\s]+(\d{4})\s*$").ok()?;
    let c = re.captures(s)?;
    let raw = format!("{}-{}-{}", &c[1], &c[2], &c[3]);
    chrono::NaiveDate::parse_from_str(&raw, "%d-%b-%Y")
        .ok()
        .map(|d| d.format("%d-%b-%Y").to_string())
}

/// Reconstruct dated rows, informational rows, and wrapped descriptions.
/// Reports ambiguous lines rather than silently treating them as transactions.
pub fn reconstruct_transaction_rows(pages: &[Page]) -> RowReport {
    let mut report = RowReport::default();
    for page in pages {
        let lines = &page.lines;
        let mut i = 0;
        while let Some((_, end, cols)) = detect_txn_columns(lines, i) {
            i = end + 1;
            let mut last_y = None;
            while i < lines.len() {
                if let Some((first, _, _)) = detect_txn_columns(lines, i) {
                    if first == i {
                        break;
                    }
                }
                let cells = assign_cells(&lines[i], &cols);
                let date_cell = cells.get("Date").map(String::as_str).unwrap_or("");
                if let Some(date) = parse_date(date_cell) {
                    let description = cells.get("Transaction").cloned().unwrap_or_default();
                    let units = decimal(cells.get("Units"));
                    let (transaction_type, dividend_rate) =
                        get_transaction_type(&description, units);
                    report.rows.push(TransactionRow {
                        page: page.number,
                        date,
                        description,
                        amount: decimal(cells.get("Amount")),
                        units,
                        nav: decimal(cells.get("Price").or_else(|| cells.get("NAV"))),
                        balance: decimal(cells.get("Unit Balance")),
                        transaction_type,
                        dividend_rate,
                        stamp_duty: Decimal::ZERO,
                        stt: Decimal::ZERO,
                        tds: Decimal::ZERO,
                    });
                    last_y = Some(lines[i].y);
                } else if let (Some(text), Some(y)) = (continuation(&cells), last_y) {
                    if (y - lines[i].y).abs() <= CONTINUATION_MAX_GAP {
                        if let Some(row) = report.rows.last_mut() {
                            if row.page == page.number {
                                row.description.push(' ');
                                row.description.push_str(text);
                                let (kind, rate) =
                                    get_transaction_type(&row.description, row.units);
                                row.transaction_type = kind;
                                row.dividend_rate = rate;
                            }
                        }
                        last_y = Some(lines[i].y);
                    }
                } else if !cells.is_empty() {
                    let content = lines[i].text();
                    if content.contains("Closing Unit Balance")
                        || content.contains("Folio No:")
                        || content.contains("Registrar :")
                    {
                        break;
                    }
                    // Ignore decorative/footer text; report any numeric row that may be financial.
                    if cells.contains_key("Units") || cells.contains_key("Amount") {
                        report.issues.push(RowIssue {
                            page: page.number,
                            message: "unrecognized financial-looking row".into(),
                            text: content,
                        });
                    }
                }
                i += 1;
            }
            if i >= lines.len() {
                break;
            }
            i += 1;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::extract::{Char, Line};
    fn line(items: &[(&str, f32)], y: f32) -> Line {
        let mut chars = Vec::new();
        for (text, x) in items {
            for (i, value) in text.chars().enumerate() {
                chars.push(Char {
                    value,
                    x0: *x + i as f32 * 4.0,
                    x1: *x + (i + 1) as f32 * 4.0,
                    y0: y,
                    y1: y + 7.0,
                    font: "A".into(),
                    atom: 0,
                });
            }
        }
        Line { chars, y }
    }
    #[test]
    fn detects_six_columns() {
        // CAMS can split "Unit Balance" across two nearby header baselines.
        // Do not overlap the words at identical coordinates on one baseline.
        let header1 = line(
            &[
                ("Date", 10.0),
                ("Transaction", 65.0),
                ("Amount", 320.0),
                ("Units", 390.0),
                ("Price", 450.0),
                ("Unit", 510.0),
            ],
            100.0,
        );
        let header2 = line(&[("Balance", 510.0)], 92.0);
        let c = detect_txn_columns(&[header1, header2], 0).unwrap().2;
        assert!(c.iter().any(|x| x.label == "Unit Balance"));
        assert!(c.iter().any(|x| x.label == "Amount"));
    }
    #[test]
    fn detects_continuation() {
        let mut c = BTreeMap::new();
        c.insert("Transaction".into(), "continued description".into());
        assert_eq!(continuation(&c), Some("continued description"));
    }
    #[test]
    fn parses_parentheses() {
        assert_eq!(
            decimal(Some(&"(1,234.500)".into())),
            Some(Decimal::from_str("-1234.500").unwrap())
        );
    }
}
