//! Native Rust port of classification helpers from codereverser/casparser v1.5.0.
//! Source: casparser/parsers/_classify.py and casparser/enums.py.
//! Upstream license: MIT. Copyright remains with original contributors.
//! This file ports transaction classification, scheme-name normalization and gift-folio extraction.
//! Dependencies: regex = "1", rust_decimal = "1".
use regex::Regex;
use rust_decimal::Decimal;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(non_camel_case_types)]
pub enum TransactionType {
    PURCHASE,
    PURCHASE_SIP,
    REDEMPTION,
    DIVIDEND_PAYOUT,
    DIVIDEND_REINVEST,
    SWITCH_IN,
    SWITCH_IN_MERGER,
    SWITCH_OUT,
    SWITCH_OUT_MERGER,
    STT_TAX,
    STAMP_DUTY_TAX,
    TDS_TAX,
    SEGREGATION,
    GIFT_IN,
    GIFT_OUT,
    TRANSMISSION_IN,
    TRANSMISSION_OUT,
    BONUS,
    MISC,
    UNKNOWN,
    REVERSAL,
}
impl TransactionType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PURCHASE => "PURCHASE",
            Self::PURCHASE_SIP => "PURCHASE_SIP",
            Self::REDEMPTION => "REDEMPTION",
            Self::DIVIDEND_PAYOUT => "DIVIDEND_PAYOUT",
            Self::DIVIDEND_REINVEST => "DIVIDEND_REINVEST",
            Self::SWITCH_IN => "SWITCH_IN",
            Self::SWITCH_IN_MERGER => "SWITCH_IN_MERGER",
            Self::SWITCH_OUT => "SWITCH_OUT",
            Self::SWITCH_OUT_MERGER => "SWITCH_OUT_MERGER",
            Self::STT_TAX => "STT_TAX",
            Self::STAMP_DUTY_TAX => "STAMP_DUTY_TAX",
            Self::TDS_TAX => "TDS_TAX",
            Self::SEGREGATION => "SEGREGATION",
            Self::GIFT_IN => "GIFT_IN",
            Self::GIFT_OUT => "GIFT_OUT",
            Self::TRANSMISSION_IN => "TRANSMISSION_IN",
            Self::TRANSMISSION_OUT => "TRANSMISSION_OUT",
            Self::BONUS => "BONUS",
            Self::MISC => "MISC",
            Self::UNKNOWN => "UNKNOWN",
            Self::REVERSAL => "REVERSAL",
        }
    }
}
fn contains_pattern(pattern: &str, s: &str) -> bool {
    Regex::new(pattern).expect("constant regex").is_match(s)
}
/// Equivalent to upstream `extract_gift_folio`.
pub fn extract_gift_folio(description: &str) -> Option<String> {
    Regex::new(r"(?i)Folio\s+No\s*[:.]\s*(\d+)")
        .unwrap()
        .captures(description)
        .map(|c| c[1].to_owned())
}
/// Equivalent to upstream `get_transaction_type`.
/// `None` units indicates a non-unit event, distinct from zero units.
pub fn get_transaction_type(
    description: &str,
    units: Option<Decimal>,
) -> (TransactionType, Option<Decimal>) {
    use TransactionType::*;
    let d = description.to_lowercase();
    let dividend_re =
        Regex::new(r"(?is)(?:div\.|dividend|idcw).*?@\s*Rs\.\s*([\d\.]+)(?:\s+per\s+unit)?")
            .unwrap();
    if let Some(c) = dividend_re.captures(&d) {
        let rate = Decimal::from_str(&c[1]).ok();
        return (
            if d.contains("reinvest") {
                DIVIDEND_REINVEST
            } else {
                DIVIDEND_PAYOUT
            },
            rate,
        );
    }
    let Some(u) = units else {
        return (
            if d.contains("stt") {
                STT_TAX
            } else if d.contains("stamp") {
                STAMP_DUTY_TAX
            } else if d.contains("tds") {
                TDS_TAX
            } else {
                MISC
            },
            None,
        );
    };
    let stp = contains_pattern(r"(?i)\bs\s*t\s*p\b", &d);
    let reversal = contains_pattern(
        r"(?i)revers(?:al|ed)|rejection|dishonoured|mismatch|insufficient\s+balance|payment\s+not\s+received",
        &d,
    );
    let kind = if u > Decimal::ZERO {
        if d.contains("gift") {
            GIFT_IN
        } else if reversal {
            REVERSAL
        } else if d.contains("transmission") {
            TRANSMISSION_IN
        } else if d.contains("switch") || stp {
            if d.contains("merger") {
                SWITCH_IN_MERGER
            } else {
                SWITCH_IN
            }
        } else if d.contains("segregat") {
            SEGREGATION
        } else if d.contains("bonus") {
            BONUS
        } else if d.contains("sip")
            || d.contains("systematic")
            || contains_pattern(r"(?i)instal+ment", &d)
            || contains_pattern(r"(?is)sys.+?invest", &d)
        {
            PURCHASE_SIP
        } else {
            PURCHASE
        }
    } else if u < Decimal::ZERO {
        if d.contains("gift") {
            GIFT_OUT
        } else if reversal {
            REVERSAL
        } else if d.contains("transmission") {
            TRANSMISSION_OUT
        } else if d.contains("switch") || stp {
            if d.contains("merger") {
                SWITCH_OUT_MERGER
            } else {
                SWITCH_OUT
            }
        } else {
            REDEMPTION
        }
    } else {
        UNKNOWN
    };
    (kind, None)
}
/// Equivalent to upstream `get_parsed_scheme_name`.
pub fn get_parsed_scheme_name(name: &str) -> String {
    let old = Regex::new(r"(?is)\((formerly|erstwhile).+?\)").unwrap();
    let demat = Regex::new(r"(?is)\((Demat|Non-Demat).*").unwrap();
    let spaces = Regex::new(r"\s+").unwrap();
    let a = old.replace_all(name, "");
    let b = demat.replace_all(a.trim(), "");
    let c = spaces.replace_all(b.trim(), " ");
    // Upstream trims trailing punctuation after whitespace normalization.
    let punctuation = Regex::new(r"[^a-zA-Z0-9_)]+$").unwrap();
    punctuation.replace_all(c.trim(), "").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dec(v: &str) -> Decimal {
        Decimal::from_str(v).unwrap()
    }
    #[test]
    fn statutory_charges() {
        assert_eq!(
            get_transaction_type("*** Stamp Duty ***", None).0,
            TransactionType::STAMP_DUTY_TAX
        );
        assert_eq!(
            get_transaction_type("*** STT Paid ***", None).0,
            TransactionType::STT_TAX
        );
    }
    #[test]
    fn systematic_and_switches() {
        assert_eq!(
            get_transaction_type("Purchase - SIP - Instalment 1/961", Some(dec("12.715"))).0,
            TransactionType::PURCHASE_SIP
        );
        assert_eq!(
            get_transaction_type("S T P Out", Some(dec("-4.0"))).0,
            TransactionType::SWITCH_OUT
        );
        assert_eq!(
            get_transaction_type("Switch-In merger", Some(dec("3"))).0,
            TransactionType::SWITCH_IN_MERGER
        );
    }
    #[test]
    fn dividends() {
        let (t, rate) =
            get_transaction_type("Reinvestment of IDCW @ Rs. 2.75 per unit", Some(dec("5")));
        assert_eq!(t, TransactionType::DIVIDEND_REINVEST);
        assert_eq!(rate, Some(dec("2.75")));
    }
    #[test]
    fn folio_and_name() {
        assert_eq!(
            extract_gift_folio("Gift to Folio No.87654321"),
            Some("87654321".into())
        );
        assert_eq!(
            get_parsed_scheme_name("Fund (erstwhile Old Name) (Non-Demat) - "),
            "Fund"
        );
    }
}
