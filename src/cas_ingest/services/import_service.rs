use rusqlite::Connection;
use std::collections::HashMap;
use tracing::{debug_span, trace, warn};

use crate::cas_ingest::parsers::parse_cas_pdf;
use crate::cas_ingest::repository::cas_store::{
    CasImportSummary, CasTransactionInput, IdentityMismatch, detect_cas_identity_mismatches,
    import_cas_transactions_named,
};
use crate::state::{NavProvider, ResolvedSchemeInfo};

pub struct CasImportReport {
    pub summary: CasImportSummary,
    pub statement_from: String,
    pub parse_warnings: Vec<String>,
    pub scheme_meta: Vec<crate::cas_ingest::parsers::casparser_adapter::SchemeOpeningMeta>,
}

pub enum CasImportOutcome {
    Imported(CasImportReport),
    MismatchWarning(Vec<IdentityMismatch>),
}

pub fn process_and_import_cams_pdf(
    nav_provider: &dyn NavProvider,
    portfolio_conn: &mut Connection,
    file_name: &str,
    pdf_bytes: &[u8],
    pdf_password: Option<&str>,
    profile_name: &str,
    profile_email: &str,
    confirm_mismatch: bool,
) -> Result<CasImportOutcome, String> {
    let _span = debug_span!("process_and_import_cams_pdf", pdf_bytes = pdf_bytes.len()).entered();
    let parsed_stmt = parse_cas_pdf(pdf_bytes, pdf_password)?;
    if parsed_stmt.transactions.is_empty() {
        return Err("No mutual fund transactions were found in the uploaded CAS PDF".to_string());
    }

    if !confirm_mismatch {
        let mut pans: Vec<String> = Vec::new();
        for t in &parsed_stmt.transactions {
            let p = t.pan.trim().to_uppercase();
            if !p.is_empty() && !pans.contains(&p) { pans.push(p); }
        }
        let mismatches = detect_cas_identity_mismatches(
            portfolio_conn, profile_name, profile_email,
            &parsed_stmt.investor_name, &parsed_stmt.investor_email, &pans,
        );
        if !mismatches.is_empty() {
            return Ok(CasImportOutcome::MismatchWarning(mismatches));
        }
    }

    let mut isin_cache: HashMap<String, Option<ResolvedSchemeInfo>> = HashMap::new();
    let mut enriched_inputs: Vec<CasTransactionInput> =
        Vec::with_capacity(parsed_stmt.transactions.len());

    let mut min_date = parsed_stmt.statement_from.clone();
    let mut max_date = parsed_stmt.statement_to.clone();

    for mut tx in parsed_stmt.transactions {
        if min_date.is_empty() || tx.tx_date < min_date {
            min_date = tx.tx_date.clone();
        }
        if max_date.is_empty() || tx.tx_date > max_date {
            max_date = tx.tx_date.clone();
        }

        let isin_clean = tx.isin.trim().to_uppercase();
        let resolved = isin_cache.entry(isin_clean.clone()).or_insert_with(|| {
            let found = nav_provider.resolve_scheme_by_isin(&isin_clean).ok().flatten();
            if let Some(ref m) = found {
                trace!(
                    isin = %isin_clean,
                    scheme_code = m.scheme_code,
                    category = %m.category,
                    amc = %m.amc_name,
                    "Resolved CAS ISIN against AMFI scheme master"
                );
            } else {
                warn!(isin = %isin_clean, fund = %tx.fund_name, "Unmapped CAS ISIN; no matching AMFI scheme_code found");
            }
            found
        });

        if let Some(meta) = resolved {
            tx.scheme_code = Some(meta.scheme_code);
            if tx.amc_name.trim().is_empty() {
                tx.amc_name = meta.amc_name.clone();
            }
            if !meta.category.trim().is_empty() && meta.category != "Other" {
                tx.category = meta.category.clone();
            }
            if tx.fund_name.trim().is_empty() {
                tx.fund_name = meta.canonical_name.clone();
            }
        } else if tx.amc_name.trim().is_empty() {
            tx.amc_name = infer_amc_from_fund_name(&tx.fund_name);
        }

        tx.isin = isin_clean;
        enriched_inputs.push(tx);
    }

    let prev_day = chrono::NaiveDate::parse_from_str(&min_date, "%Y-%m-%d")
        .map(|d| (d - chrono::Duration::days(1)).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|_| min_date.clone());
    for sm in &parsed_stmt.scheme_meta {
        let isin_up = sm.isin.trim().to_uppercase();
        if !sm.pdf_math_ok || sm.open_units <= 0.001 { continue; }
        let prior_u: f64 = portfolio_conn.query_row(
            "SELECT COALESCE(SUM(t.units), 0.0) FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE f.folio_no = ?1 AND t.isin = ?2 AND t.tx_date < ?3 AND t.tx_type != 'OPENING_BALANCE'",
            rusqlite::params![sm.folio_no.trim(), isin_up, min_date], |r| r.get(0),
        ).unwrap_or(0.0);
        let delta_u = sm.open_units - prior_u;
        if delta_u > 0.005 {
            let meta = isin_cache.get(&isin_up).and_then(|o| o.as_ref());
            let prior_cost: f64 = portfolio_conn.query_row(
                "SELECT COALESCE(SUM(CASE WHEN t.units > 0 THEN t.gross_amount ELSE -t.gross_amount END), 0.0) FROM transactions t JOIN folios f ON f.id = t.folio_id WHERE f.folio_no = ?1 AND t.isin = ?2 AND t.tx_date < ?3 AND t.tx_type != 'OPENING_BALANCE'",
                rusqlite::params![sm.folio_no.trim(), isin_up, min_date], |r| r.get(0),
            ).unwrap_or(0.0);
            let cost = sm.pre_period_cost.map(|pc| (pc - prior_cost).max(0.0)).unwrap_or_else(|| delta_u * sm.first_tx_nav);
            let nav = if delta_u > 0.0 { cost / delta_u } else { sm.first_tx_nav };
            enriched_inputs.push(CasTransactionInput {
                folio_no: sm.folio_no.clone(), amc_name: if sm.amc_name.is_empty() { meta.map(|m| m.amc_name.clone()).unwrap_or_default() } else { sm.amc_name.clone() },
                registrar: "CAMS/KFINTECH".into(), investor_name: parsed_stmt.investor_name.clone(), pan: sm.pan.clone(), kyc_status: sm.kyc_status.clone(),
                isin: isin_up, scheme_code: meta.map(|m| m.scheme_code).or(sm.scheme_code), fund_name: sm.fund_name.clone(),
                category: meta.map(|m| m.category.clone()).filter(|c| c != "Other").unwrap_or_else(|| sm.category.clone()),
                tx_date: prev_day.clone(), tx_type: "OPENING_BALANCE".into(),
                description: format!("CAS Opening Balance prior to {min_date}"), units: delta_u, nav, gross_amount: cost, stamp_duty: 0.0, stt: 0.0, net_amount: cost, balance_units: Some(sm.open_units),
            });
        }
    }

    let summary = import_cas_transactions_named(portfolio_conn, file_name, &min_date, &max_date, pdf_bytes, &enriched_inputs)?;
    Ok(CasImportOutcome::Imported(CasImportReport { summary, statement_from: min_date, parse_warnings: parsed_stmt.parse_warnings, scheme_meta: parsed_stmt.scheme_meta }))
}

fn infer_amc_from_fund_name(fund_name: &str) -> String {
    fund_name
        .split_whitespace()
        .next()
        .map(|first| format!("{} Mutual Fund", first))
        .unwrap_or_else(|| "Unknown AMC".to_string())
}

pub struct DirectCasIngestProvider;

impl crate::state::CasIngestProvider for DirectCasIngestProvider {
    fn import_pdf_for_user(
        &self,
        state: &crate::state::AppState,
        user_id: &str,
        file_name: &str,
        pdf_bytes: &[u8],
        pdf_password: Option<&str>,
    ) -> Result<crate::state::CasPdfImportStats, String> {
        let nav = state.nav()?;
        let vault = state.vault()?;
        let id_prov = state.identity_provider.as_deref().ok_or("IdentityProvider not configured")?;
        let (p_name, p_email) = id_prov.get_user_contact(user_id);
        let mut conn = id_prov.open_user_vault(user_id, vault)?;
        match process_and_import_cams_pdf(nav, &mut conn, file_name, pdf_bytes, pdf_password, &p_name, &p_email, true)? {
            CasImportOutcome::Imported(rep) => {
                let s = rep.summary;
                if s.inserted_count > 0 {
                    let _ = state.nav_events_tx.send(serde_json::json!({
                        "kind": "cas_imported", "user_id": user_id,
                        "message": format!("CAS imported: {} new transaction(s) added", s.inserted_count)
                    }).to_string());
                }
                Ok(crate::state::CasPdfImportStats { total_parsed: s.total_parsed, inserted_count: s.inserted_count, skipped_duplicates: s.skipped_duplicates })
            }
            CasImportOutcome::MismatchWarning(_) => Err("CAS identity mismatch".into()),
        }
    }
}
