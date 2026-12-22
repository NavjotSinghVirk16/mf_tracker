//! Deterministic CAMS/KFintech detailed-CAS orchestration on positioned PDFium lines.
//! Uses sequence-based token mapping (`parse_line_sequence`) paired with stateful
//! Folio -> Scheme -> Opening/Closing Balance reconciliation. No silent financial corrections.
use crate::parsers::cams_rows::{
    ParsedLineKind, RowIssue, TransactionRow, detect_txn_columns, parse_decimal_token,
    parse_line_sequence,
};
use crate::parsers::classify::TransactionType;
use crate::parsers::classify::{get_parsed_scheme_name, get_transaction_type};
use crate::parsers::extract::{Page, extract_pages};
use regex::Regex;
use rust_decimal::Decimal;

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

fn charge_type(desc: &str) -> Option<TransactionType> {
    let d = desc.to_ascii_lowercase();
    if d.contains("stamp duty") || d.contains("stamp") {
        Some(TransactionType::STAMP_DUTY_TAX)
    } else if d.contains("stt paid") || d.contains("stt") {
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

/// Parse one CAMS/KFintech detailed CAS from PDFium positioned lines.
/// Reports unresolved rows and discrepancies; callers must reject imports
/// if `issues` is nonempty.
pub fn parse_cams_pdf(bytes: &[u8], password: Option<&str>) -> Result<CasReport, String> {
    let pages = extract_pages(bytes, password)?;
    Ok(parse_cams_pages(&pages))
}

pub fn parse_cams_pages(pages: &[Page]) -> CasReport {
    let folio_re =
        Regex::new(r"(?i)Folio\s+No\s*:\s*([0-9A-Za-z]+(?:\s*/\s*[0-9A-Za-z]+)?)").unwrap();
    let isin_re = Regex::new(r"(?i)\b(IN[A-Z0-9]{10})\b").unwrap();
    // Handles line-wrapped ISINs like `... - ISIN: INF Registrar : CAMS` followed by `109K01CB3(Advisor:...`
    let split_isin_prefix_re = Regex::new(r"(?i)ISIN\s*:\s*(IN[A-Z0-9]{1,9})\b").unwrap();
    let scheme_re =
        Regex::new(r"(?i)^(?:[A-Z0-9]+\s*-\s*)?(.+?)\s*-\s*(?:ISIN|Registrar)\s*:").unwrap();
    let opening_re =
        Regex::new(r"(?i)Opening\s+Unit\s+Balance\s*:?\s*([\(]?[\d,]+(?:\.\d+)?[\)]?)")
            .unwrap();
    let closing_re =
        Regex::new(r"(?i)Closing\s+Unit\s+Balance\s*:?\s*([\(]?[\d,]+(?:\.\d+)?[\)]?)")
            .unwrap();
    let footer_re = Regex::new(r"(?i)^Page\s+\d+\s+of\s+\d+$").unwrap();
    let bare_or_fee_date_re = Regex::new(
        r"(?i)^(\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4})(?:\s+([\(]?[\d,]+\.\d+[\)]?))?$",
    )
    .unwrap();
    let leading_date_re =
        Regex::new(r"(?i)^\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4}\b").unwrap();
    // Matches a rejected/unprocessed zero-unit redemption or transaction row where Amount & Units
    // are blank and only Price & unchanged Unit Balance appear:
    // e.g. `13-Mar-2023 Redemption Directly credited to your Bank account (DCB) (17.58) 1,931.001`
    let zero_unit_two_num_re = Regex::new(
        r"(?i)^(\d{1,2}[-\s]+[A-Za-z]{3}[-\s]+\d{4})\s+(.+?)\s+([\(]?[\d,]+\.\d+[\)]?)\s+([\d,]+\.\d+)$",
    )
    .unwrap();

    let mut report = CasReport::default();
    let mut folio = String::new();
    let mut active: Option<Scheme> = None;
    let mut pending_isin_prefix: Option<String> = None;

    for page in pages {
        let lines = &page.lines;
        let mut i = 0;
        while i < lines.len() {
            let text = lines[i].text();
            let trimmed = text.trim();

            if trimmed.is_empty()
                || footer_re.is_match(trimmed)
                || trimmed.eq_ignore_ascii_case("Consolidated Account Statement")
            {
                i += 1;
                continue;
            }

            if let Some(c) = folio_re.captures(trimmed) {
                finish(&mut report, &mut active, page.number);
                folio = c[1].trim().to_string();
                pending_isin_prefix = None;
                i += 1;
                continue;
            }

            if !folio.is_empty() {
                if let Some(c) = scheme_re.captures(trimmed) {
                    finish(&mut report, &mut active, page.number);
                    let extracted_isin = isin_re
                        .captures(trimmed)
                        .map(|m| m[1].to_uppercase())
                        .unwrap_or_default();
                    pending_isin_prefix = if extracted_isin.is_empty() {
                        split_isin_prefix_re
                            .captures(trimmed)
                            .map(|m| m[1].to_uppercase())
                    } else {
                        None
                    };
                    active = Some(Scheme {
                        folio: folio.clone(),
                        isin: extracted_isin,
                        name: get_parsed_scheme_name(c[1].trim()),
                        opening: None,
                        closing: None,
                        calculated: None,
                        transactions: vec![],
                    });
                    i += 1;
                    continue;
                }
            }

            if let Some(s) = active.as_mut() {
                if s.isin.is_empty() {
                    if let Some(c) = isin_re.captures(trimmed) {
                        s.isin = c[1].to_uppercase();
                        pending_isin_prefix = None;
                    } else if let Some(ref prefix) = pending_isin_prefix {
                        if let Some(tok) = trimmed.split([' ', '(']).next() {
                            let cand = format!("{}{}", prefix, tok.trim().to_uppercase());
                            if isin_re.is_match(&cand) {
                                s.isin = cand;
                                pending_isin_prefix = None;
                            }
                        }
                    }
                }
                if trimmed.contains("Opening Unit Balance") {
                    s.opening = opening_re
                        .captures(trimmed)
                        .and_then(|c| parse_decimal_token(&c[1]))
                        .or_else(|| {
                            lines
                                .get(i + 1)
                                .and_then(|next| parse_decimal_token(next.text().trim()))
                        });
                    i += 1;
                    continue;
                }
                if trimmed.contains("Closing Unit Balance") {
                    s.closing = closing_re
                        .captures(trimmed)
                        .and_then(|c| parse_decimal_token(&c[1]))
                        .or_else(|| {
                            lines
                                .get(i + 1)
                                .and_then(|next| parse_decimal_token(next.text().trim()))
                        });
                    i += 1;
                    continue;
                }
            }

            if let Some((start, end, _)) = detect_txn_columns(lines, i) {
                if start == i {
                    i = end + 1;
                    continue;
                }
            }

            if let Some(s) = active.as_mut() {
                if s.opening.is_none() || s.closing.is_some() {
                    i += 1;
                    continue;
                }

                let mut combined = trimmed.to_string();
                if let Some(next_line) = lines.get(i + 1) {
                    let next_trimmed = next_line.text();
                    let next_t = next_trimmed.trim();
                    if next_t.starts_with("***")
                        && (lines[i].y - next_line.y).abs() <= lines[i].height
                    {
                        if let Some((d_part, rest_part)) = trimmed.split_once(char::is_whitespace)
                        {
                            combined = format!("{} {} {}", d_part, next_t, rest_part.trim());
                        } else {
                            combined = format!("{} {}", trimmed, next_t);
                        }
                        i += 1;
                    } else if leading_date_re.is_match(trimmed)
                        && !leading_date_re.is_match(next_t)
                        && !next_t.contains("Closing Unit Balance")
                        && !next_t.contains("Folio No:")
                        && !footer_re.is_match(next_t)
                    {
                        let cand = format!("{} {}", trimmed, next_t);
                        if matches!(
                            parse_line_sequence(&cand),
                            Ok(ParsedLineKind::Transaction { .. })
                        ) {
                            combined = cand;
                            i += 1;
                        }
                    }
                }

                if let Some(fc) = bare_or_fee_date_re.captures(&combined) {
                    let fee_date = fc[1].trim();
                    if let Some(amt_match) = fc.get(2) {
                        if let Some(fee_val) = parse_decimal_token(amt_match.as_str()) {
                            let parent = s.transactions.iter_mut().rev().find(|t| {
                                t.date == fee_date && t.units.is_some_and(|u| u != Decimal::ZERO)
                            });
                            if let Some(parent) = parent {
                                if parent.units.is_some_and(|u| u < Decimal::ZERO) {
                                    parent.stt += fee_val;
                                } else {
                                    parent.stamp_duty += fee_val;
                                }
                            } else {
                                report.issues.push(RowIssue {
                                    page: page.number,
                                    message: "statutory charge without same-date parent".into(),
                                    text: combined,
                                });
                            }
                        }
                    }
                    i += 1;
                    continue;
                }

                // Handle zero-unit / reversed redemption lines where Amount & Units are blank
                // and only Price + unchanged Unit Balance are printed (e.g. `13-Mar-2023 Redemption ... (17.58) 1,931.001`)
                if let Some(zc) = zero_unit_two_num_re.captures(&combined) {
                    if let Some(bal) = parse_decimal_token(&zc[4]) {
                        let prev = s
                            .transactions
                            .iter()
                            .rev()
                            .find_map(|t| t.balance)
                            .or(s.opening);
                        if prev.is_some_and(|p| (p - bal).abs() <= Decimal::new(11, 4)) {
                            i += 1;
                            continue;
                        }
                    }
                }

                match parse_line_sequence(&combined) {
                    Ok(ParsedLineKind::Transaction {
                        date,
                        description,
                        amount,
                        units,
                        nav,
                        balance,
                    }) => {
                        let (kind, rate) = get_transaction_type(&description, Some(units));
                        let row = TransactionRow {
                            page: page.number,
                            date,
                            description,
                            amount: Some(amount),
                            units: Some(units),
                            nav: Some(nav),
                            balance: Some(balance),
                            transaction_type: kind,
                            dividend_rate: rate,
                            stamp_duty: Decimal::ZERO,
                            stt: Decimal::ZERO,
                            tds: Decimal::ZERO,
                        };

                        if let Some(prev) = s
                            .transactions
                            .iter()
                            .rev()
                            .find_map(|t| t.balance)
                            .or(s.opening)
                        {
                            if (prev + units - balance).abs() > Decimal::new(11, 4) {
                                report.issues.push(RowIssue {
                                    page: page.number,
                                    message: format!(
                                        "running units mismatch: {prev}+{units}!={balance}"
                                    ),
                                    text: combined.clone(),
                                });
                            }
                        }
                        s.transactions.push(row);
                    }
                    Ok(ParsedLineKind::DividendPayout {
                        date,
                        description,
                        amount,
                    }) => {
                        let (kind, rate) =
                            get_transaction_type(&description, Some(Decimal::ZERO));
                        s.transactions.push(TransactionRow {
                            page: page.number,
                            date,
                            description,
                            amount: Some(amount),
                            units: Some(Decimal::ZERO),
                            nav: None,
                            balance: None,
                            transaction_type: kind,
                            dividend_rate: rate,
                            stamp_duty: Decimal::ZERO,
                            stt: Decimal::ZERO,
                            tds: Decimal::ZERO,
                        });
                    }
                    Ok(ParsedLineKind::NonUnitEvent { .. }) => {}
                    Ok(ParsedLineKind::StarEvent {
                        date,
                        label,
                        amount,
                    }) => {
                        if let Some(fee_kind) = charge_type(&label) {
                            if let Some(value) = amount {
                                let parent = s.transactions.iter_mut().rev().find(|t| {
                                    t.date == date
                                        && t.units.is_some_and(|u| u != Decimal::ZERO)
                                });
                                if let Some(parent) = parent {
                                    match fee_kind {
                                        TransactionType::STAMP_DUTY_TAX => {
                                            parent.stamp_duty += value
                                        }
                                        TransactionType::STT_TAX => parent.stt += value,
                                        TransactionType::TDS_TAX => parent.tds += value,
                                        _ => {}
                                    }
                                } else {
                                    report.issues.push(RowIssue {
                                        page: page.number,
                                        message: "statutory charge without same-date parent"
                                            .into(),
                                        text: combined.clone(),
                                    });
                                }
                            } else {
                                report.issues.push(RowIssue {
                                    page: page.number,
                                    message: "statutory charge missing amount".into(),
                                    text: trimmed.to_string(),
                                });
                            }
                        }
                    }
                    Ok(ParsedLineKind::Continuation { text: cont_text }) => {
                        if let Some(last) = s.transactions.last_mut() {
                            last.description.push(' ');
                            last.description.push_str(&cont_text);
                            let (kind, rate) =
                                get_transaction_type(&last.description, last.units);
                            last.transaction_type = kind;
                            last.dividend_rate = rate;
                        }
                    }
                    Ok(ParsedLineKind::Other) => {}
                    Err(msg) => {
                        report.issues.push(RowIssue {
                            page: page.number,
                            message: msg,
                            text: combined,
                        });
                    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_full_cams_pdf() {
        let Ok(bytes) = std::fs::read("data/sample_cams.pdf") else {
            println!("Skipping verify_full_cams_pdf (data/sample_cams.pdf not found)");
            return;
        };
        let pwd = std::env::var("CAS_PWD").unwrap_or_else(|_| "N@v111111".to_string());
        let report = parse_cams_pdf(&bytes, Some(&pwd)).expect("PDF extraction failed");
        println!(
            "Parsed {} schemes, {} issues",
            report.schemes.len(),
            report.issues.len()
        );
        for issue in report.issues.iter().take(15) {
            println!("  ISSUE: {:?}", issue);
        }
        assert!(report.issues.is_empty(), "Expected 0 CAMS parse issues");
    }
}
