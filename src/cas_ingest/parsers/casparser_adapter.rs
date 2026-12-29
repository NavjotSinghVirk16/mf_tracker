use super::serde_helpers::CasJsonRoot;
use crate::cas_ingest::repository::cas_store::CasTransactionInput;
use chrono::NaiveDate;
use tracing::info;

#[derive(Debug, Clone, serde::Serialize)]
pub struct SchemeOpeningMeta {
    pub folio_no: String, pub amc_name: String, pub pan: String, pub kyc_status: String,
    pub isin: String, pub scheme_code: Option<i64>, pub fund_name: String, pub category: String,
    pub open_units: f64, pub close_units: f64, pub pre_period_cost: Option<f64>,
    pub first_tx_nav: f64, pub pdf_math_ok: bool,
}

#[derive(Debug, Clone)]
pub struct ParsedCasStatement {
    pub statement_from: String,
    pub statement_to: String,
    pub investor_name: String,
    pub investor_email: String,
    pub parse_warnings: Vec<String>,
    pub scheme_meta: Vec<SchemeOpeningMeta>,
    pub transactions: Vec<CasTransactionInput>,
}

/// Parses `casparser` JSON output into enriched `CasTransactionInput` records, pairing
/// statutory tax/charge rows (`STAMP_DUTY_TAX`, `STT_TAX`, `TDS_TAX`) with their parent
/// financial transaction on the same date.
pub fn parse_casparser_json(raw_json: &str) -> Result<ParsedCasStatement, String> {
    let root: CasJsonRoot = serde_json::from_str(raw_json).map_err(|e| {
        let preview: String = raw_json.chars().take(200).collect();
        format!("Failed deserializing casparser JSON ({}): {:?}", e, preview)
    })?;

    let investor_name = root.investor_info.name.trim().to_string();
    let investor_email = root.investor_info.email.trim().to_lowercase();
    let statement_from = normalize_date_str(&root.statement_period.from)
        .unwrap_or_else(|| root.statement_period.from.trim().to_string());
    let statement_to = normalize_date_str(&root.statement_period.to)
        .unwrap_or_else(|| root.statement_period.to.trim().to_string());

    let mut transactions: Vec<CasTransactionInput> = Vec::new();
    let mut scheme_meta: Vec<SchemeOpeningMeta> = Vec::new();

    for folio in &root.folios {
        let folio_no = folio.folio.trim().to_string();
        let amc_name = folio.amc.trim().to_string();
        let pan = folio.pan.trim().to_string();
        let kyc_status = match (folio.kyc.trim(), folio.pan_kyc.trim()) {
            ("", "") => String::new(),
            (k, "") => k.to_string(),
            ("", pk) => format!("PAN KYC: {}", pk),
            (k, pk) => format!("{} (PAN: {})", k, pk),
        };

        for scheme in &folio.schemes {
            let isin = scheme.isin.trim().to_uppercase();
            if isin.is_empty() {
                continue;
            }

            let fund_name = scheme.scheme.trim().to_string();
            let amfi_code: Option<i64> = scheme.amfi.trim().parse::<i64>().ok();
            let category = normalize_scheme_category(&scheme.scheme_type, &fund_name);

            let scheme_start_idx = transactions.len();

            for tx in &scheme.transactions {
                let Some(tx_date) = normalize_date_str(&tx.date) else {
                    continue;
                };

                let kind_upper = tx.tx_type.trim().to_uppercase();
                let desc_clean = tx.description.trim().to_string();
                let desc_lower = desc_clean.to_ascii_lowercase();

                // Pair statutory charges (Stamp Duty / STT / TDS) with the preceding
                // financial transaction in the same scheme on the same date.
                if matches!(
                    kind_upper.as_str(),
                    "STAMP_DUTY_TAX" | "STT_TAX" | "TDS_TAX"
                ) {
                    if let Some(fee_raw) = tx.amount {
                        let fee_val = fee_raw.abs();
                        if let Some(parent) = transactions[scheme_start_idx..]
                            .iter_mut()
                            .rev()
                            .find(|p| p.tx_date == tx_date && p.units.abs() > 1e-9)
                        {
                            if kind_upper == "STAMP_DUTY_TAX" {
                                parent.stamp_duty = round2(parent.stamp_duty + fee_val);
                                parent.gross_amount = round2(parent.net_amount + parent.stamp_duty);
                            } else if kind_upper == "STT_TAX" {
                                parent.stt = round2(parent.stt + fee_val);
                                let net_mag = (parent.gross_amount.abs() - parent.stt).max(0.0);
                                parent.net_amount = if parent.gross_amount < 0.0 {
                                    -round2(net_mag)
                                } else {
                                    round2(net_mag)
                                };
                            }
                        }
                    }
                    continue;
                }

                // Skip non-financial informational rows (SIP registered, zero-balance SIP, etc.)
                if matches!(kind_upper.as_str(), "MISC" | "UNKNOWN")
                    || desc_lower.contains("zero balance sip")
                    || desc_lower.contains("zsip")
                {
                    continue;
                }

                let units = tx.units.unwrap_or(0.0);
                let amount = tx.amount.unwrap_or(0.0);
                let nav = tx.nav.unwrap_or(0.0);

                // Ignore zero-unit non-dividend events (e.g., rejected/reversed rows)
                if units.abs() <= 1e-9 && kind_upper != "DIVIDEND_PAYOUT" {
                    continue;
                }

                let mapped_type = map_casparser_tx_type(&kind_upper, &desc_clean, units);

                transactions.push(CasTransactionInput {
                    folio_no: folio_no.clone(),
                    amc_name: amc_name.clone(),
                    registrar: "CAMS/KFINTECH".to_string(),
                    investor_name: investor_name.clone(),
                    pan: pan.clone(),
                    kyc_status: kyc_status.clone(),
                    isin: isin.clone(),
                    scheme_code: amfi_code,
                    fund_name: fund_name.clone(),
                    category: category.clone(),
                    tx_date,
                    tx_type: mapped_type.to_string(),
                    description: desc_clean,
                    units,
                    nav,
                    gross_amount: amount,
                    stamp_duty: 0.0,
                    stt: 0.0,
                    net_amount: amount,
                    balance_units: tx.balance,
                });
            }

            let slice = &transactions[scheme_start_idx..];
            let open_u = scheme.open.unwrap_or(0.0);
            let close_u = scheme.close.unwrap_or(0.0);
            let period_net: f64 = slice.iter().map(|t| t.units).sum();
            let close_ok = scheme.close_calculated.map_or(true, |cc| (cc - close_u).abs() <= 0.002);
            let pdf_math_ok = close_ok && ((open_u + period_net) - close_u).abs() <= 0.002;
            let period_buy_cost: f64 = slice.iter().filter(|t| t.units > 0.0 && t.tx_type != "Reversal").map(|t| t.gross_amount.abs()).sum();
            let pre_cost = scheme.valuation.cost.map(|vc| (vc - period_buy_cost).max(0.0));
            let first_nav = slice.iter().find(|t| t.nav > 0.0).map(|t| t.nav).unwrap_or(0.0);
            scheme_meta.push(SchemeOpeningMeta {
                folio_no: folio_no.clone(), amc_name: amc_name.clone(), pan: pan.clone(), kyc_status: kyc_status.clone(),
                isin: isin.clone(), scheme_code: amfi_code, fund_name: fund_name.clone(), category: category.clone(),
                open_units: open_u, close_units: close_u, pre_period_cost: pre_cost, first_tx_nav: first_nav, pdf_math_ok,
            });
        }
    }

    if transactions.is_empty() {
        return Err("No mutual fund transactions were extracted by casparser".to_string());
    }

    info!(
        %statement_from,
        %statement_to,
        tx_count = transactions.len(),
        folios = root.folios.len(),
        "Parsed CAS statement JSON successfully"
    );

    Ok(ParsedCasStatement {
        statement_from,
        statement_to,
        investor_name,
        investor_email,
        parse_warnings: root.parse_warnings,
        scheme_meta,
        transactions,
    })
}

fn map_casparser_tx_type(kind: &str, description: &str, units: f64) -> &'static str {
    if crate::utils::is_reversal_description(kind, description) {
        return "Reversal";
    }
    match kind {
        "PURCHASE" => "Purchase",
        "PURCHASE_SIP" => "SIP",
        "REDEMPTION" => "Redemption",
        "SWITCH_IN" | "SWITCH_IN_MERGER" => "Switch-In",
        "SWITCH_OUT" | "SWITCH_OUT_MERGER" => "Switch-Out",
        "DIVIDEND_REINVEST" => "Dividend-Reinvest",
        "DIVIDEND_PAYOUT" => "DIVIDEND",
        "BONUS" => "Bonus",
        "SEGREGATION" => "Segregation",
        "GIFT_IN" => "Gift-In",
        "GIFT_OUT" => "Gift-Out",
        "TRANSMISSION_IN" => "Transmission-In",
        "TRANSMISSION_OUT" => "Transmission-Out",
        _ => {
            if units < 0.0 {
                "Redemption"
            } else {
                "Purchase"
            }
        }
    }
}

fn normalize_scheme_category(raw_type: &str, fund_name: &str) -> String {
    let cfg = crate::cas_ingest::config::CasIngestConfig::load();
    let combined = format!("{} {}", raw_type, fund_name).to_lowercase();
    let matches_any = |kws: &[String]| kws.iter().any(|k| !k.trim().is_empty() && combined.contains(&k.trim().to_lowercase()));
    if matches_any(&cfg.equity_keywords) {
        "Equity".to_string()
    } else if matches_any(&cfg.debt_keywords) {
        "Debt".to_string()
    } else if matches_any(&cfg.hybrid_keywords) {
        "Hybrid".to_string()
    } else {
        "Other".to_string()
    }
}

fn normalize_date_str(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let fmts = crate::cas_ingest::config::CasIngestConfig::load().date_formats;
    for fmt in &fmts {
        if let Ok(d) = NaiveDate::parse_from_str(s, fmt) {
            return Some(d.format("%Y-%m-%d").to_string());
        }
    }
    None
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_casparser_json_with_string_and_float_fields() {
        let sample_json = r#"{
            "statement_period": { "from": "01-Apr-2024", "to": "20-Dec-2026" },
            "investor_info": { "name": "NAVJOT SINGH", "email": null, "mobile": null },
            "folios": [
                {
                    "folio": "11517224 / 19",
                    "amc": "HDFC Mutual Fund",
                    "PAN": "ABCDE1234F",
                    "KYC": "OK",
                    "PANKYC": "OK",
                    "schemes": [
                        {
                            "scheme": "HDFC Mid-Cap Opportunities Fund - Direct Plan - Growth Option",
                            "isin": "INF179K01XQ0",
                            "amfi": "118989",
                            "type": "EQUITY",
                            "transactions": [
                                {
                                    "date": "2024-11-18",
                                    "description": "Systematic Investment (18)",
                                    "amount": "4999.75",
                                    "units": "25.1234",
                                    "nav": "199.0077",
                                    "balance": "25.1234",
                                    "type": "PURCHASE_SIP",
                                    "dividend_rate": null
                                },
                                {
                                    "date": "2024-11-18",
                                    "description": "*** Stamp Duty ***",
                                    "amount": "0.25",
                                    "units": null,
                                    "nav": null,
                                    "balance": null,
                                    "type": "STAMP_DUTY_TAX",
                                    "dividend_rate": null
                                }
                            ]
                        }
                    ]
                }
            ]
        }"#;

        let parsed = parse_casparser_json(sample_json).expect("Failed parsing casparser JSON");
        assert_eq!(parsed.statement_from, "2024-04-01");
        assert_eq!(parsed.statement_to, "2026-12-20");
        assert_eq!(parsed.investor_name, "NAVJOT SINGH");
        assert_eq!(parsed.transactions.len(), 1);

        let tx = &parsed.transactions[0];
        assert_eq!(tx.folio_no, "11517224 / 19");
        assert_eq!(tx.scheme_code, Some(118989));
        assert_eq!(tx.tx_type, "SIP");
        assert!((tx.gross_amount - 5000.00).abs() < 1e-6);
        assert!((tx.stamp_duty - 0.25).abs() < 1e-6);
        assert!((tx.net_amount - 4999.75).abs() < 1e-6);
    }

    #[test]
    fn test_casparser_stt_pairing_reversals_and_zsip_filtering() {
        let json = r#"{
            "statement_period": { "from": "01/01/2026", "to": "31/03/2026" },
            "investor_info": { "name": "TEST USER" },
            "folios": [{
                "folio": "778899", "amc": "SBI Mutual Fund", "PAN": "AAAAA0000A", "KYC": "OK", "PANKYC": "OK",
                "schemes": [{
                    "scheme": "SBI Small Cap Fund - Direct Growth", "isin": "INF200K01T51", "amfi": "125497", "type": "EQUITY",
                    "transactions": [
                        { "date": "10-Jan-2026", "description": "Zero Balance SIP", "amount": 0, "units": 0, "nav": 0, "type": "MISC" },
                        { "date": "15-Jan-2026", "description": "SIP Purchase", "amount": 5000.0, "units": 25.0, "nav": 200.0, "type": "PURCHASE_SIP" },
                        { "date": "18-Jan-2026", "description": "Payment not received - NACH return", "amount": -5000.0, "units": -25.0, "nav": 200.0, "type": "REDEMPTION" },
                        { "date": "20-Feb-2026", "description": "Redemption", "amount": -10000.0, "units": -45.0, "nav": 222.2222, "type": "REDEMPTION" },
                        { "date": "20-Feb-2026", "description": "STT Paid", "amount": 1.0, "units": null, "nav": null, "type": "STT_TAX" }
                    ]
                }]
            }]
        }"#;
        let parsed = parse_casparser_json(json).unwrap();
        assert_eq!(parsed.transactions.len(), 3);
        assert_eq!(parsed.transactions[1].tx_type, "Reversal");
        assert!((parsed.transactions[2].stt - 1.0).abs() < 1e-6);
        assert!((parsed.transactions[2].net_amount - (-9999.0)).abs() < 1e-6);
    }
}
