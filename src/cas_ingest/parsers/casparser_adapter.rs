use super::serde_helpers::CasJsonRoot;
use crate::state::CasLedgerTx;
use crate::utils::round2;
use chrono::NaiveDate;
use tracing::info;

#[derive(Debug, Clone, serde::Serialize)]
pub struct SchemeOpeningMeta {
    pub folio_no: String,
    pub amc_name: String,
    pub pan: String,
    pub kyc_status: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub open_units: f64,
    pub close_units: f64,
    pub pre_period_cost: Option<f64>,
    pub first_tx_nav: f64,
    pub pdf_math_ok: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UnmatchedTaxNotice {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub tx_date: String,
    pub tax_kind: String,
    pub amount: f64,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct ParsedCasStatement {
    pub statement_from: String,
    pub statement_to: String,
    pub investor_name: String,
    pub investor_email: String,
    pub parse_warnings: Vec<String>,
    pub unmatched_taxes: Vec<UnmatchedTaxNotice>,
    pub scheme_meta: Vec<SchemeOpeningMeta>,
    pub transactions: Vec<CasLedgerTx>,
}

fn applicable_tax_rate(slabs: &[crate::cas_ingest::config::TaxRateSlab], tx_date: &str) -> f64 {
    slabs.iter()
        .filter(|s| s.from.trim() <= tx_date)
        .max_by(|a, b| a.from.trim().cmp(b.from.trim()))
        .map(|s| s.rate.max(0.0))
        .unwrap_or(0.0)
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

    let cfg = crate::cas_ingest::config::CasIngestConfig::load();
    let mut transactions: Vec<CasLedgerTx> = Vec::new();
    let mut unmatched_taxes: Vec<UnmatchedTaxNotice> = Vec::new();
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

                if matches!(kind_upper.as_str(), "STAMP_DUTY_TAX" | "STT_TAX" | "TDS_TAX") {
                    if let Some(fee_raw) = tx.amount.filter(|v| v.abs() > 1e-9) {
                        let fee_val = round2(fee_raw.abs());
                        let matched = pair_statutory_tax(
                            &mut transactions[scheme_start_idx..],
                            &tx_date,
                            &kind_upper,
                            fee_val,
                            &cfg,
                        );
                        if let Err(reason) = matched {
                            unmatched_taxes.push(UnmatchedTaxNotice {
                                folio_no: folio_no.clone(), isin: isin.clone(), fund_name: fund_name.clone(),
                                tx_date, tax_kind: kind_upper, amount: fee_val, reason,
                            });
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

                transactions.push(CasLedgerTx {
                    folio_no: folio_no.clone(),
                    amc_id: 0,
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

            let tol = cfg.reconciliation_tolerance.max(0.0);
            let slice = &transactions[scheme_start_idx..];
            let open_u = scheme.open.unwrap_or(0.0);
            let close_u = scheme.close.unwrap_or(0.0);
            let period_net: f64 = slice.iter().map(|t| t.units).sum();
            let close_ok = scheme
                .close_calculated
                .map_or(true, |cc| (cc - close_u).abs() <= tol);
            let pdf_math_ok = close_ok && ((open_u + period_net) - close_u).abs() <= tol;
            let period_buy_cost: f64 = slice
                .iter()
                .filter(|t| t.units > 0.0 && t.tx_type != "Reversal")
                .map(|t| t.gross_amount.abs())
                .sum();
            let pre_cost = scheme
                .valuation
                .cost
                .map(|vc| (vc - period_buy_cost).max(0.0));
            let first_nav = slice
                .iter()
                .find(|t| t.nav > 0.0)
                .map(|t| t.nav)
                .unwrap_or(0.0);
            scheme_meta.push(SchemeOpeningMeta {
                folio_no: folio_no.clone(),
                amc_name: amc_name.clone(),
                pan: pan.clone(),
                kyc_status: kyc_status.clone(),
                isin: isin.clone(),
                scheme_code: amfi_code,
                fund_name: fund_name.clone(),
                category: category.clone(),
                open_units: open_u,
                close_units: close_u,
                pre_period_cost: pre_cost,
                first_tx_nav: first_nav,
                pdf_math_ok,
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
        unmatched_taxes,
        scheme_meta,
        transactions,
    })
}

fn pair_statutory_tax(
    slice: &mut [CasLedgerTx],
    tx_date: &str,
    kind: &str,
    fee_val: f64,
    cfg: &crate::cas_ingest::config::CasIngestConfig,
) -> Result<(), String> {
    let is_elig = |p: &CasLedgerTx| -> bool {
        if p.tx_date != tx_date || p.tx_type == "Reversal" { return false; }
        match kind {
            "STAMP_DUTY_TAX" => p.units > 1e-9,
            "STT_TAX" => p.units < -1e-9 && matches!(p.category.as_str(), "Equity" | "Hybrid"),
            "TDS_TAX" => p.units < -1e-9 || p.tx_type == "DIVIDEND",
            _ => false,
        }
    };
    let (rate, tol) = match kind {
        "STAMP_DUTY_TAX" => (applicable_tax_rate(&cfg.stamp_duty_rates, tx_date), cfg.stamp_duty_tolerance),
        "STT_TAX" => (applicable_tax_rate(&cfg.stt_rates, tx_date), cfg.stt_tolerance),
        _ => (0.0, f64::INFINITY),
    };
    let mut best_idx: Option<usize> = None;
    let mut best_score = (true, f64::INFINITY);
    for (idx, p) in slice.iter().enumerate() {
        if !is_elig(p) { continue; }
        let untaxed = match kind {
            "STAMP_DUTY_TAX" => p.stamp_duty.abs() <= 1e-9,
            "STT_TAX" => p.stt.abs() <= 1e-9,
            _ => true,
        };
        let raw_mag = p.net_amount.abs();
        let diff = if rate > 0.0 { (raw_mag * rate - fee_val).abs() } else { 0.0 };
        if rate > 0.0 && diff > tol && untaxed { continue; }
        let score = (!untaxed, diff);
        if score < best_score { best_score = score; best_idx = Some(idx); }
    }
    let Some(idx) = best_idx else {
        return Err(format!("No eligible same-day parent transaction matched {kind} ₹{fee_val:.2}"));
    };
    let parent = &mut slice[idx];
    if kind == "STAMP_DUTY_TAX" {
        parent.stamp_duty = round2(parent.stamp_duty + fee_val);
        parent.gross_amount = round2(parent.net_amount + parent.stamp_duty);
    } else {
        parent.stt = round2(parent.stt + fee_val);
        let net_mag = (parent.gross_amount.abs() - parent.stt).max(0.0);
        parent.net_amount = if parent.gross_amount < 0.0 { -round2(net_mag) } else { round2(net_mag) };
    }
    Ok(())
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
    let matches_any = |kws: &[String]| {
        kws.iter()
            .any(|k| !k.trim().is_empty() && combined.contains(&k.trim().to_lowercase()))
    };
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
