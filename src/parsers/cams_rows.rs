//! Sequence-based CAMS/KFintech transaction row parser.
//! Uses the detected table header (`Date | Transaction | Amount | Units | Price/NAV | Unit Balance`)
//! as a structural section marker, then maps each row's left-to-right token sequence
//! directly to the column sequence—zero hardcoded column pixel widths.
use crate::parsers::classify::{TransactionType, get_transaction_type};
use crate::parsers::extract::Line;
use regex::Regex;
use rust_decimal::Decimal;
use std::collections::BTreeSet;
use std::str::FromStr;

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

#[derive(Debug, Clone, PartialEq)]
pub enum ParsedLineKind {
    /// Standard financial transaction with `[Amount, Units, Price/NAV, Unit Balance]`
    Transaction {
        date: String,
        description: String,
        amount: Decimal,
        units: Decimal,
        nav: Decimal,
        balance: Decimal,
    },
    /// Dividend / IDCW payout row (`Amount` only, `units = 0`)
    DividendPayout {
        date: String,
        description: String,
        amount: Decimal,
    },
    /// Non-unit informational / zero-balance SIP row (e.g. `Zero balance SIP ZSIP 3,000.00 0.000`)
    NonUnitEvent {
        date: String,
        description: String,
    },
    /// Centered `*** ... ***` event or statutory tax row (`Stamp Duty`, `STT Paid`, `TDS`, `SIP Registered`, etc.)
    StarEvent {
        date: String,
        label: String,
        amount: Option<Decimal>,
    },
    /// Wrapped description line without a leading date (e.g. `less STT`)
    Continuation { text: String },
    /// Non-transaction line (metadata, load structure, empty)
    Other,
}

fn header_label(s: &str) -> bool {
    matches!(
        s,
        "Date" | "Transaction" | "Amount" | "Units" | "Price" | "Unit" | "Balance" | "NAV"
    )
}

/// Detects the transaction table header across 1 or 2 physical baselines (CAMS and KFin templates)
/// using a window proportional to line height (`2.2 * line.height`).
pub fn detect_txn_columns(lines: &[Line], start: usize) -> Option<(usize, usize, Vec<Column>)> {
    if start >= lines.len() {
        return None;
    }
    let window_y = 2.2 * lines[start].height;
    let mut words: Vec<(String, f32, f32)> = Vec::new();
    let mut last = start;

    for j in start..lines.len() {
        if (lines[start].y - lines[j].y).abs() > window_y {
            break;
        }
        let mut chars = lines[j].chars.clone();
        chars.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let min_gap = 0.25 * lines[j].height;
        for c in chars {
            if let Some(prev) = words.last_mut() {
                if c.x0 - prev.2 <= min_gap {
                    prev.0.push(c.value);
                    prev.2 = prev.2.max(c.x1);
                    continue;
                }
            }
            words.push((c.value.to_string(), c.x0, c.x1));
        }
        last = j;
    }

    let hits: BTreeSet<&str> = words
        .iter()
        .filter(|(w, _, _)| header_label(w))
        .map(|(w, _, _)| w.as_str())
        .collect();

    if hits.len() < 4 {
        return None;
    }

    let mut cols = Vec::new();
    for (text, x0, x1) in &words {
        if text.eq_ignore_ascii_case("Unit Balance") || text.eq_ignore_ascii_case("UnitBalance") {
            cols.push(Column {
                label: "Unit Balance".into(),
                x_lo: *x0,
                x_hi: *x1,
                right_aligned: true,
            });
        } else if text == "Unit" {
            if let Some((_, bx0, bx1)) = words.iter().find(|(b, _, _)| b == "Balance") {
                cols.push(Column {
                    label: "Unit Balance".into(),
                    x_lo: x0.min(*bx0),
                    x_hi: x1.max(*bx1),
                    right_aligned: true,
                });
            }
        } else if matches!(
            text.as_str(),
            "Date" | "Transaction" | "Amount" | "Units" | "Price" | "NAV"
        ) {
            cols.push(Column {
                label: text.clone(),
                x_lo: *x0,
                x_hi: *x1,
                right_aligned: !matches!(text.as_str(), "Date" | "Transaction"),
            });
        }
    }
    cols.sort_by(|a, b| a.x_lo.total_cmp(&b.x_lo));
    cols.dedup_by(|a, b| a.label == b.label);

    if cols.iter().any(|c| c.label == "Date") && cols.iter().any(|c| c.label == "Transaction") {
        Some((start, last, cols))
    } else {
        None
    }
}

/// Parses a CAMS/KFintech numeric token, handling parentheses `(1,234.50)` and commas.
pub fn parse_decimal_token(token: &str) -> Option<Decimal> {
    let s = token.trim();
    if s.is_empty() {
        return None;
    }
    let neg = (s.starts_with('(') && s.ends_with(')')) || s.starts_with('-');
    let inner = s
        .trim_start_matches(['(', '-'])
        .trim_end_matches(')')
        .replace(',', "");
    if inner.is_empty() || !inner.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Decimal::from_str(&inner)
        .ok()
        .map(|v| if neg { -v } else { v })
}

fn parse_date_token(s: &str) -> Option<String> {
    let re = Regex::new(r"(?i)^(\d{1,2})[-\s]+([A-Za-z]{3})[-\s]+(\d{4})$").ok()?;
    let c = re.captures(s.trim())?;
    let raw = format!("{}-{}-{}", &c[1], &c[2], &c[3]);
    chrono::NaiveDate::parse_from_str(&raw, "%d-%b-%Y")
        .ok()
        .map(|d| d.format("%d-%b-%Y").to_string())
}

/// Classifies and parses a single line's token sequence against the CAMS/KFintech column order:
/// `[Date] [Transaction ...] [Amount] [Units] [Price/NAV] [Unit Balance]`.
pub fn parse_line_sequence(text: &str) -> Result<ParsedLineKind, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(ParsedLineKind::Other);
    }

    // Ignore statement period banner lines like "01-Apr-2003 To 10-Dec-2026"
    let period_banner_re = Regex::new(
        r"(?i)^\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4}\s+To\s+\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4}$",
    )
    .unwrap();
    if period_banner_re.is_match(trimmed) {
        return Ok(ParsedLineKind::Other);
    }

    // Check for leading DD-MMM-YYYY date
    let leading_date_re =
        Regex::new(r"(?i)^(\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4})(?:\s+(.*))?$").unwrap();

    let Some(caps) = leading_date_re.captures(trimmed) else {
        return Ok(ParsedLineKind::Continuation {
            text: trimmed.to_string(),
        });
    };

    let Some(date) = parse_date_token(&caps[1]) else {
        return Ok(ParsedLineKind::Other);
    };

    let rest = caps.get(2).map(|m| m.as_str().trim()).unwrap_or("");
    if rest.is_empty() {
        return Err("dated row missing transaction details".to_string());
    }

    // Handle centered `*** ... ***` audit/charge rows
    let star_re = Regex::new(
        r"^\*{2,}\s*(.+?)\s*\*{2,}(?:\s+([\(]?[\d,]+(?:\.\d+)?[\)]?))?$",
    )
    .unwrap();
    if let Some(sc) = star_re.captures(rest) {
        let label = sc[1].trim().to_string();
        let amount = sc.get(2).and_then(|m| parse_decimal_token(m.as_str()));
        return Ok(ParsedLineKind::StarEvent {
            date,
            label,
            amount,
        });
    }

    // Split `rest` into whitespace-separated tokens and collect trailing numeric tokens
    // mapped right-to-left to `[Unit Balance, Price/NAV, Units, Amount]`.
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let mut trailing_nums: Vec<Decimal> = Vec::new();
    let mut split_idx = tokens.len();

    while split_idx > 0 && trailing_nums.len() < 4 {
        let tok = tokens[split_idx - 1];
        if tok.contains('.') {
            if let Some(val) = parse_decimal_token(tok) {
                trailing_nums.push(val);
                split_idx -= 1;
                continue;
            }
        }
        break;
    }

    trailing_nums.reverse();
    let description = tokens[..split_idx].join(" ");
    let desc_lower = description.to_ascii_lowercase();

    match trailing_nums.len() {
        4 => Ok(ParsedLineKind::Transaction {
            date,
            description,
            amount: trailing_nums[0],
            units: trailing_nums[1],
            nav: trailing_nums[2],
            balance: trailing_nums[3],
        }),
        2 if desc_lower.contains("zero balance sip") || desc_lower.contains("zsip") => {
            // Non-financial failed/zero-balance SIP attempt ("05-Mar-2019 Zero balance SIP ZSIP 3,000.00 0.000")
            Ok(ParsedLineKind::NonUnitEvent { date, description })
        }
        1 => {
            let (kind, _) = get_transaction_type(&description, Some(Decimal::ZERO));
            if kind == TransactionType::DIVIDEND_PAYOUT {
                Ok(ParsedLineKind::DividendPayout {
                    date,
                    description,
                    amount: trailing_nums[0],
                })
            } else {
                Err(format!(
                    "dated row has only 1 numeric column ({}): {}",
                    trailing_nums[0], trimmed
                ))
            }
        }
        _ => Err(format!(
            "dated row expected 4 numeric columns [Amount, Units, Price, Balance], found {}: {}",
            trailing_nums.len(),
            trimmed
        )),
    }
}
