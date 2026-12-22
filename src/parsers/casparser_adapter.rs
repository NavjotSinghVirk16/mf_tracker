//! Subprocess adapter invoking Python `casparser` CLI (`--output json`)
//! on temporary in-memory PDF bytes, deserializing its structured JSON output,
//! pairing statutory charges (`STAMP_DUTY_TAX`, `STT_TAX`, `TDS_TAX`) with their
//! parent transactions, and mapping directly into `CasTransactionInput`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use chrono::NaiveDate;
use rand::RngCore;
use serde::Deserialize;

use crate::repository::portfolio_repo::CasTransactionInput;

#[derive(Debug, Clone)]
pub struct ParsedCasStatement {
    pub statement_from: String,
    pub statement_to: String,
    pub investor_name: String,
    pub transactions: Vec<CasTransactionInput>,
}

#[derive(Debug, Deserialize)]
struct CasJsonRoot {
    #[serde(default)]
    statement_period: Option<StatementPeriodJson>,
    #[serde(default)]
    investor_info: Option<InvestorInfoJson>,
    #[serde(default)]
    folios: Vec<FolioJson>,
}

#[derive(Debug, Deserialize)]
struct StatementPeriodJson {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

#[derive(Debug, Deserialize)]
struct InvestorInfoJson {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct FolioJson {
    #[serde(default)]
    folio: String,
    #[serde(default)]
    amc: String,
    #[serde(rename = "PAN", default)]
    pan: String,
    #[serde(rename = "KYC", default)]
    kyc: String,
    #[serde(rename = "PANKYC", default)]
    pan_kyc: String,
    #[serde(default)]
    schemes: Vec<SchemeJson>,
}

#[derive(Debug, Deserialize)]
struct SchemeJson {
    #[serde(default)]
    scheme: String,
    #[serde(default)]
    isin: Option<String>,
    #[serde(default)]
    amfi: Option<String>,
    #[serde(default, rename = "type")]
    scheme_type: Option<String>,
    #[serde(default)]
    open: Option<String>,
    #[serde(default)]
    close: Option<String>,
    #[serde(default)]
    close_calculated: Option<String>,
    #[serde(default)]
    transactions: Vec<TxJson>,
}

#[derive(Debug, Deserialize)]
struct TxJson {
    #[serde(default)]
    date: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    amount: Option<f64>,
    #[serde(default)]
    units: Option<f64>,
    #[serde(default)]
    nav: Option<f64>,
    #[serde(default)]
    balance: Option<f64>,
    #[serde(rename = "type", default)]
    tx_type: String,
    #[serde(default)]
    dividend_rate: Option<f64>,
}

/// RAII guard that deletes the temporary PDF file as soon as parsing completes or errors.
struct TempPdfGuard {
    path: PathBuf,
}

impl TempPdfGuard {
    fn new(bytes: &[u8]) -> Result<Self, String> {
        let mut rnd = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut rnd);
        let filename = format!("mf_cas_{}.pdf", hex::encode(rnd));
        let path = std::env::temp_dir().join(filename);
        fs::write(&path, bytes)
            .map_err(|e| format!("Failed writing temporary CAS PDF to disk: {}", e))?;
        Ok(Self { path })
    }
}

impl Drop for TempPdfGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Resolves the `casparser` executable path via `CASPARSER_BIN` env var,
/// falling back to `/opt/casparser/bin/casparser` or `casparser` in `PATH`.
fn resolve_casparser_bin() -> String {
    if let Ok(bin) = std::env::var("CASPARSER_BIN") {
        let trimmed = bin.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let opt_bin = PathBuf::from("/opt/casparser/bin/casparser");
    if opt_bin.exists() {
        return opt_bin.to_string_lossy().to_string();
    }
    "casparser".to_string()
}

/// Runs `casparser <temp_pdf> [-p <password>] --output json` and converts the JSON
/// payload into `ParsedCasStatement` ready for `import_cas_transactions`.
pub fn parse_cas_pdf(
    pdf_bytes: &[u8],
    password: Option<&str>,
) -> Result<ParsedCasStatement, String> {
    let temp_pdf = TempPdfGuard::new(pdf_bytes)?;
    let bin = resolve_casparser_bin();

    let mut cmd = Command::new(&bin);
    cmd.arg(&temp_pdf.path);

    if let Some(pwd) = password.map(str::trim).filter(|p| !p.is_empty()) {
        cmd.arg("-p").arg(pwd);
    }

    cmd.arg("--output").arg("json");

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
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(format!("casparser failed (check PDF password): {}", detail));
    }

    let raw_json = String::from_utf8(output.stdout)
        .map_err(|e| format!("casparser returned non-UTF-8 output: {}", e))?;

    parse_casparser_json(&raw_json)
}

/// Parses raw JSON produced by `casparser --output json` into normalized `CasTransactionInput` rows.
pub fn parse_casparser_json(raw_json: &str) -> Result<ParsedCasStatement, String> {
    let root: CasJsonRoot = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed deserializing casparser JSON: {}", e))?;

    let investor_name = root
        .investor_info
        .as_ref()
        .map(|i| i.name.trim().to_string())
        .unwrap_or_default();

    let mut parsed_rows: Vec<CasTransactionInput> = Vec::new();
    let mut min_tx_date: Option<String> = None;
    let mut max_tx_date: Option<String> = None;

    for folio in root.folios {
        let folio_no = folio.folio.trim().to_string();
        let amc_name = folio.amc.trim().to_string();
        let pan = folio.pan.trim().to_string();
        let kyc_status = match (folio.kyc.trim(), folio.pan_kyc.trim()) {
            ("", "") => String::new(),
            (k, "") => k.to_string(),
            ("", pk) => format!("PAN: {}", pk),
            (k, pk) => format!("{} (PAN: {})", k, pk),
        };

        for scheme in folio.schemes {
            if scheme.transactions.is_empty() {
                continue;
            }

            let isin = scheme
                .isin
                .as_deref()
                .map(|s| s.trim().to_uppercase())
                .unwrap_or_default();
            if isin.is_empty() {
                return Err(format!(
                    "casparser scheme '{}' in folio '{}' is missing an ISIN",
                    scheme.scheme, folio_no
                ));
            }

            let amfi_code: Option<i64> = scheme
                .amfi
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|s| s.parse::<i64>().ok());

            let fund_name = scheme.scheme.trim().to_string();
            let category = infer_category_from_scheme(&fund_name, scheme.scheme_type.as_deref());

            // Validate unit reconciliation if casparser reported both `close` and `close_calculated`
            if let (Some(close_s), Some(calc_s)) =
                (scheme.close.as_deref(), scheme.close_calculated.as_deref())
            {
                if let (Ok(c1), Ok(c2)) = (close_s.trim().parse::<f64>(), calc_s.trim().parse::<f64>())
                {
                    if (c1 - c2).abs() > 0.002 {
                        return Err(format!(
                            "Unit balance mismatch in '{}' (Folio {}): CAS close {} != calculated {}",
                            fund_name, folio_no, c1, c2
                        ));
                    }
                }
            }

            let scheme_start_idx = parsed_rows.len();

            for tx in scheme.transactions {
                let iso_date = normalize_cas_date(&tx.date)?;
                let kind = tx.tx_type.trim().to_uppercase();

                // Pair statutory tax rows with the preceding same-date financial transaction
                if matches!(kind.as_str(), "STAMP_DUTY_TAX" | "STT_TAX" | "TDS_TAX") {
                    let fee_val = tx.amount.unwrap_or(0.0).abs();
                    if fee_val > 0.0 {
                        let parent = parsed_rows[scheme_start_idx..]
                            .iter_mut()
                            .rev()
                            .find(|p| p.tx_date == iso_date && p.units.abs() > 1e-9);

                        if let Some(parent) = parent {
                            match kind.as_str() {
                                "STAMP_DUTY_TAX" => {
                                    parent.stamp_duty = round2(parent.stamp_duty + fee_val);
                                    if parent.units > 0.0 {
                                        parent.gross_amount =
                                            round2(parent.net_amount + parent.stamp_duty);
                                    }
                                }
                                "STT_TAX" => {
                                    parent.stt = round2(parent.stt + fee_val);
                                    if parent.units < 0.0 {
                                        let net_mag =
                                            (parent.gross_amount.abs() - parent.stt).max(0.0);
                                        parent.net_amount = if parent.gross_amount < 0.0 {
                                            -round2(net_mag)
                                        } else {
                                            round2(net_mag)
                                        };
                                    }
                                }
                                "TDS_TAX" => {
                                    parent.stt = round2(parent.stt + fee_val);
                                    if parent.tx_type == "DIVIDEND" {
                                        parent.net_amount =
                                            round2((parent.gross_amount - fee_val).max(0.0));
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    continue;
                }

                // Skip non-financial administrative events
                if matches!(kind.as_str(), "MISC" | "UNKNOWN") && tx.units.unwrap_or(0.0).abs() < 1e-9
                {
                    continue;
                }

                let units = tx.units.unwrap_or(0.0);
                let amount = tx.amount.unwrap_or(0.0);
                let nav = tx.nav.unwrap_or(0.0);

                if units.abs() < 1e-9 && kind != "DIVIDEND_PAYOUT" {
                    continue;
                }

                let mapped_type = map_casparser_tx_type(&kind, units);

                if min_tx_date.as_ref().is_none_or(|m| &iso_date < m) {
                    min_tx_date = Some(iso_date.clone());
                }
                if max_tx_date.as_ref().is_none_or(|m| &iso_date > m) {
                    max_tx_date = Some(iso_date.clone());
                }

                parsed_rows.push(CasTransactionInput {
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
                    tx_date: iso_date,
                    tx_type: mapped_type.to_string(),
                    description: tx.description.trim().to_string(),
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

    if parsed_rows.is_empty() {
        return Err("No mutual fund transactions found in casparser output".to_string());
    }

    let fallback_from = min_tx_date.unwrap_or_default();
    let fallback_to = max_tx_date.unwrap_or_default();

    let (statement_from, statement_to) = match root.statement_period {
        Some(sp) => {
            let f = normalize_cas_date(&sp.from).unwrap_or(fallback_from);
            let t = normalize_cas_date(&sp.to).unwrap_or(fallback_to);
            (f, t)
        }
        None => (fallback_from, fallback_to),
    };

    Ok(ParsedCasStatement {
        statement_from,
        statement_to,
        investor_name,
        transactions: parsed_rows,
    })
}

fn map_casparser_tx_type(kind: &str, units: f64) -> &'static str {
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
        "REVERSAL" => "Reversal",
        _ if units > 0.0 => "Purchase",
        _ if units < 0.0 => "Redemption",
        _ => "Other",
    }
}

fn normalize_cas_date(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Empty date in casparser output".to_string());
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.format("%Y-%m-%d").to_string());
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%d-%b-%Y") {
        return Ok(d.format("%Y-%m-%d").to_string());
    }
    Err(format!("Unrecognized casparser date format: '{}'", s))
}

fn infer_category_from_scheme(fund_name: &str, scheme_type: Option<&str>) -> String {
    let combined = format!(
        "{} {}",
        fund_name.to_lowercase(),
        scheme_type.unwrap_or("").to_lowercase()
    );
    if combined.contains("equity")
        || combined.contains("elss")
        || combined.contains("index")
        || combined.contains("etf")
        || combined.contains("mid cap")
        || combined.contains("midcap")
        || combined.contains("small cap")
        || combined.contains("smallcap")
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

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_casparser_json_with_fees_and_metadata() {
        let sample = r#"{
            "statement_period": {"from": "01-Apr-2024", "to": "20-Dec-2026"},
            "investor_info": {"name": "NAVJOT SINGH", "email": "test@example.com"},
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
                            "open": "0.000",
                            "close": "25.123",
                            "close_calculated": "25.123",
                            "transactions": [
                                {
                                    "date": "2024-11-18",
                                    "description": "Systematic Investment (18)",
                                    "amount": 4999.75,
                                    "units": 25.123,
                                    "nav": 199.01,
                                    "balance": 25.123,
                                    "type": "PURCHASE_SIP"
                                },
                                {
                                    "date": "2024-11-18",
                                    "description": "*** Stamp Duty ***",
                                    "amount": 0.25,
                                    "units": null,
                                    "nav": null,
                                    "balance": null,
                                    "type": "STAMP_DUTY_TAX"
                                }
                            ]
                        }
                    ]
                }
            ]
        }"#;

        let parsed = parse_casparser_json(sample).expect("Failed parsing sample casparser JSON");
        assert_eq!(parsed.statement_from, "2024-04-01");
        assert_eq!(parsed.statement_to, "2026-12-20");
        assert_eq!(parsed.investor_name, "NAVJOT SINGH");
        assert_eq!(parsed.transactions.len(), 1);

        let tx = &parsed.transactions[0];
        assert_eq!(tx.folio_no, "11517224 / 19");
        assert_eq!(tx.amc_name, "HDFC Mutual Fund");
        assert_eq!(tx.pan, "ABCDE1234F");
        assert_eq!(tx.kyc_status, "OK (PAN: OK)");
        assert_eq!(tx.isin, "INF179K01XQ0");
        assert_eq!(tx.scheme_code, Some(118989));
        assert_eq!(tx.tx_type, "SIP");
        assert!((tx.stamp_duty - 0.25).abs() < 1e-6);
        assert!((tx.gross_amount - 5000.00).abs() < 1e-6);
        assert!((tx.net_amount - 4999.75).abs() < 1e-6);
    }
}
