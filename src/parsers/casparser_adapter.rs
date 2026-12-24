use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use chrono::NaiveDate;
use rand::{RngCore, rngs::OsRng};
use serde::Deserialize;
use serde::de::{self, Visitor};
use tracing::{debug, error, info};

use crate::repository::portfolio_repo::CasTransactionInput;

/// Complete parsed output from `casparser` CLI JSON, preserving statement-level
/// and folio-level metadata alongside enriched transactions.
#[derive(Debug, Clone)]
pub struct ParsedCasStatement {
    pub statement_from: String,
    pub statement_to: String,
    pub investor_name: String,
    pub investor_email: String,
    pub transactions: Vec<CasTransactionInput>,
}

/// Custom serde visitor that accepts either a JSON float/int, a numeric string
/// (e.g., `"4999.75"` or `"-1,234.50"`), or `null` / `""` -> `None`.
fn de_opt_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: de::Deserializer<'de>,
{
    struct OptF64Visitor;

    impl<'de> Visitor<'de> for OptF64Visitor {
        type Value = Option<f64>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a number, numeric string, or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
            Ok(if v.is_finite() { Some(v) } else { None })
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            let trimmed = v.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed == "-" {
                return Ok(None);
            }
            let is_neg = trimmed.starts_with('(') && trimmed.ends_with(')');
            let cleaned = trimmed
                .trim_start_matches('(')
                .trim_end_matches(')')
                .replace(',', "");
            if cleaned.is_empty() {
                return Ok(None);
            }
            cleaned
                .parse::<f64>()
                .map(|val| {
                    if !val.is_finite() {
                        None
                    } else if is_neg {
                        Some(-val)
                    } else {
                        Some(val)
                    }
                })
                .map_err(de::Error::custom)
        }
    }

    deserializer.deserialize_any(OptF64Visitor)
}

/// Custom serde visitor that deserializes `null` or `""` safely into `String::new()`.
fn de_string_or_null<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: de::Deserializer<'de>,
{
    struct StringOrNullVisitor;

    impl<'de> Visitor<'de> for StringOrNullVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a string or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(String::new())
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(String::new())
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }
    }

    deserializer.deserialize_any(StringOrNullVisitor)
}

#[derive(Debug, Deserialize)]
struct CasJsonRoot {
    #[serde(default)]
    statement_period: StatementPeriodJson,
    #[serde(default)]
    investor_info: InvestorInfoJson,
    #[serde(default)]
    folios: Vec<FolioJson>,
}

#[derive(Debug, Default, Deserialize)]
struct StatementPeriodJson {
    #[serde(default, deserialize_with = "de_string_or_null")]
    from: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    to: String,
}

#[derive(Debug, Default, Deserialize)]
struct InvestorInfoJson {
    #[serde(default, deserialize_with = "de_string_or_null")]
    name: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    email: String,
}

#[derive(Debug, Deserialize)]
struct FolioJson {
    #[serde(default, deserialize_with = "de_string_or_null")]
    folio: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    amc: String,
    #[serde(rename = "PAN", default, deserialize_with = "de_string_or_null")]
    pan: String,
    #[serde(rename = "KYC", default, deserialize_with = "de_string_or_null")]
    kyc: String,
    #[serde(rename = "PANKYC", default, deserialize_with = "de_string_or_null")]
    pan_kyc: String,
    #[serde(default)]
    schemes: Vec<SchemeJson>,
}

#[derive(Debug, Deserialize)]
struct SchemeJson {
    #[serde(default, deserialize_with = "de_string_or_null")]
    scheme: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    isin: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    amfi: String,
    #[serde(rename = "type", default, deserialize_with = "de_string_or_null")]
    scheme_type: String,
    #[serde(default)]
    transactions: Vec<TxJson>,
}

#[derive(Debug, Deserialize)]
struct TxJson {
    #[serde(default, deserialize_with = "de_string_or_null")]
    date: String,
    #[serde(default, deserialize_with = "de_string_or_null")]
    description: String,
    #[serde(default, deserialize_with = "de_opt_f64")]
    amount: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    units: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    nav: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")]
    balance: Option<f64>,
    #[serde(rename = "type", default, deserialize_with = "de_string_or_null")]
    tx_type: String,
}

/// RAII guard that removes both the temporary input PDF and temporary output `.json` file
/// as soon as `casparser` finishes (even on error).
struct TempCasWorkspace {
    pdf_path: PathBuf,
    json_path: PathBuf,
}

impl TempCasWorkspace {
    fn create(bytes: &[u8]) -> Result<Self, String> {
        let mut rand_bytes = [0u8; 16];
        OsRng.fill_bytes(&mut rand_bytes);
        let token = hex::encode(rand_bytes);
        let dir = std::env::temp_dir();
        let pdf_path = dir.join(format!("mf_cas_{}.pdf", token));
        let json_path = dir.join(format!("mf_cas_{}.json", token));
        fs::write(&pdf_path, bytes).map_err(|e| format!("Failed writing temp CAS PDF: {e}"))?;
        Ok(Self {
            pdf_path,
            json_path,
        })
    }
}

impl Drop for TempCasWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.pdf_path);
        let _ = fs::remove_file(&self.json_path);
    }
}

fn resolve_casparser_bin() -> String {
    if let Ok(bin) = std::env::var("CASPARSER_BIN") {
        let trimmed = bin.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let venv_bin = "/opt/casparser/bin/casparser";
    if std::path::Path::new(venv_bin).exists() {
        venv_bin.to_string()
    } else {
        "casparser".to_string()
    }
}

/// Invokes `casparser <pdf> -p <password> -o <temp_output.json>` and deserializes the JSON file.
/// Note: `casparser` CLI determines output format from the `-o` file extension (`.json` vs `.csv`).
pub fn parse_cas_pdf(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Result<ParsedCasStatement, String> {
    let workspace = TempCasWorkspace::create(pdf_bytes)?;
    let bin = resolve_casparser_bin();
    info!(%bin, pdf_bytes = pdf_bytes.len(), has_password = password.is_some(), "Invoking casparser CLI on uploaded PDF");

    let mut cmd = Command::new(&bin);
    cmd.arg(&workspace.pdf_path)
        .arg("-o")
        .arg(&workspace.json_path);

    if let Some(pwd) = password.map(str::trim).filter(|p| !p.is_empty()) {
        cmd.arg("-p").arg(pwd);
    }

    let output = cmd.output().map_err(|e| {
        format!(
            "Failed executing casparser binary '{}': {} (set CASPARSER_BIN if installed in a custom venv)",
            bin, e
        )
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        error!(status = ?output.status.code(), %detail, "casparser CLI exited with failure");
        return Err(format!("casparser failed (check PDF password): {}", detail));
    }
    debug!(json_path = ?workspace.json_path, "casparser CLI succeeded; reading output JSON");

    let raw_json = fs::read_to_string(&workspace.json_path).map_err(|e| {
        let stdout_preview: String = String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(160)
            .collect();
        format!(
            "casparser did not produce output JSON file ({}): stdout={:?}",
            e, stdout_preview
        )
    })?;

    parse_casparser_json(&raw_json)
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
        transactions,
    })
}

fn map_casparser_tx_type(kind: &str, description: &str, units: f64) -> &'static str {
    let desc_lower = description.to_ascii_lowercase();
    if kind == "REVERSAL"
        || desc_lower.contains("reversal")
        || desc_lower.contains("reversed")
        || desc_lower.contains("bounced")
        || desc_lower.contains("dishonour")
        || desc_lower.contains("rejected")
        || desc_lower.contains("credit not received")
        || desc_lower.contains("payment not received")
        || desc_lower.contains("not realised")
        || desc_lower.contains("not realized")
        || desc_lower.contains("insufficient fund")
        || desc_lower.contains("ecs return")
        || desc_lower.contains("nach return")
    {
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
    let combined = format!("{} {}", raw_type, fund_name).to_lowercase();
    if combined.contains("equity")
        || combined.contains("elss")
        || combined.contains("index")
        || combined.contains("etf")
        || combined.contains("mid cap")
        || combined.contains("small cap")
        || combined.contains("large cap")
        || combined.contains("flexi cap")
    {
        "Equity".to_string()
    } else if combined.contains("debt")
        || combined.contains("liquid")
        || combined.contains("gilt")
        || combined.contains("money market")
        || combined.contains("overnight")
        || combined.contains("corporate bond")
    {
        "Debt".to_string()
    } else if combined.contains("hybrid")
        || combined.contains("balanced")
        || combined.contains("arbitrage")
        || combined.contains("multi asset")
    {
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
    for fmt in ["%Y-%m-%d", "%d-%b-%Y", "%d/%m/%Y", "%d-%m-%Y"] {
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
