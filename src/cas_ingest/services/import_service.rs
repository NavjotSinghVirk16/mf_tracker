use rusqlite::Connection;
use std::collections::HashMap;
use tracing::{debug_span, trace, warn};

use crate::cas_ingest::parsers::parse_cas_pdf;
use crate::state::{
    CasImportBatchStats, CasLedgerTx, NavProvider, PortfolioLedgerProvider,
    ResolvedSchemeInfo,
};

pub struct CasImportReport {
    pub summary: CasImportBatchStats,
    pub statement_from: String,
    pub parse_warnings: Vec<String>,
    pub scheme_meta: Vec<crate::cas_ingest::parsers::casparser_adapter::SchemeOpeningMeta>,
}

pub enum CasImportOutcome {
    Imported(CasImportReport),
    Staged(crate::state::StagedCasGroupDto),
    AutoRejected(String),
}

pub fn process_and_import_cams_pdf(
    nav_provider: &dyn NavProvider,
    ledger_provider: &dyn PortfolioLedgerProvider,
    portfolio_conn: &mut Connection,
    file_name: &str,
    pdf_bytes: &[u8],
    pdf_password: Option<&str>,
    profile_name: &str,
    profile_email: &str,
    confirm_mismatch: bool,
    hitl_level: &str,
) -> Result<CasImportOutcome, String> {
    process_and_import_cams_pdf_with_source(
        nav_provider, ledger_provider, portfolio_conn, "manual",
        file_name, pdf_bytes, pdf_password, profile_name, profile_email, confirm_mismatch, hitl_level,
    )
}

pub fn process_and_import_cams_pdf_with_source(
    nav_provider: &dyn NavProvider,
    ledger_provider: &dyn PortfolioLedgerProvider,
    portfolio_conn: &mut Connection,
    source: &str,
    file_name: &str,
    pdf_bytes: &[u8],
    pdf_password: Option<&str>,
    profile_name: &str,
    profile_email: &str,
    confirm_mismatch: bool,
    hitl_level: &str,
) -> Result<CasImportOutcome, String> {
    let _span = debug_span!("process_and_import_cams_pdf", pdf_bytes = pdf_bytes.len()).entered();
    let parsed_stmt = parse_cas_pdf(pdf_bytes, pdf_password)?;
    if parsed_stmt.transactions.is_empty() {
        return Err("No mutual fund transactions were found in the uploaded CAS PDF".to_string());
    }

    let mut pans: Vec<String> = Vec::new();
    for t in &parsed_stmt.transactions {
        let p = t.pan.trim().to_uppercase();
        if !p.is_empty() && !pans.contains(&p) { pans.push(p); }
    }
    let (_, policy) = ledger_provider.lookup_identity_policy(portfolio_conn, &parsed_stmt.investor_name, &parsed_stmt.investor_email, &pans);
    let mismatches = if confirm_mismatch || policy == "allow" {
        Vec::new()
    } else {
        ledger_provider.detect_identity_mismatches(
            portfolio_conn, profile_name, profile_email,
            &parsed_stmt.investor_name, &parsed_stmt.investor_email, &pans,
        )
    };
    if !confirm_mismatch && policy == "reject" {
        let label = if parsed_stmt.investor_name.trim().is_empty() { pans.first().cloned().unwrap_or_else(|| "Unknown".into()) } else { parsed_stmt.investor_name.trim().to_string() };
        return Ok(CasImportOutcome::AutoRejected(label));
    }

    let mut isin_cache: HashMap<String, Option<ResolvedSchemeInfo>> = HashMap::new();
    let mut enriched_inputs: Vec<CasLedgerTx> =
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
            tx.amc_id = meta.amc_id;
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
    let tol = crate::cas_ingest::config::CasIngestConfig::load().reconciliation_tolerance.max(0.0);
    for sm in &parsed_stmt.scheme_meta {
        let isin_up = sm.isin.trim().to_uppercase();
        if !sm.pdf_math_ok || sm.open_units <= tol { continue; }
        let (prior_u, prior_cost) =
            ledger_provider.get_prior_units_and_cost(portfolio_conn, &sm.folio_no, &isin_up, &min_date);
        let delta_u = sm.open_units - prior_u;
        if delta_u > tol {
            let meta = isin_cache.get(&isin_up).and_then(|o| o.as_ref());
            let cost = sm.pre_period_cost.map(|pc| (pc - prior_cost).max(0.0)).unwrap_or_else(|| delta_u * sm.first_tx_nav);
            let nav = if delta_u > 0.0 { cost / delta_u } else { sm.first_tx_nav };
            enriched_inputs.push(CasLedgerTx {
                folio_no: sm.folio_no.clone(), amc_id: meta.map(|m| m.amc_id).unwrap_or(0), amc_name: if sm.amc_name.is_empty() { meta.map(|m| m.amc_name.clone()).unwrap_or_default() } else { sm.amc_name.clone() },
                registrar: "CAMS/KFINTECH".into(), investor_name: parsed_stmt.investor_name.clone(), pan: sm.pan.clone(), kyc_status: sm.kyc_status.clone(),
                isin: isin_up, scheme_code: meta.map(|m| m.scheme_code).or(sm.scheme_code), fund_name: sm.fund_name.clone(),
                category: meta.map(|m| m.category.clone()).filter(|c| c != "Other").unwrap_or_else(|| sm.category.clone()),
                tx_date: prev_day.clone(), tx_type: "OPENING_BALANCE".into(),
                description: format!("CAS Opening Balance prior to {min_date}"), units: delta_u, nav, gross_amount: cost, stamp_duty: 0.0, stt: 0.0, net_amount: cost, balance_units: Some(sm.open_units),
            });
        }
    }

    if !mismatches.is_empty() {
        let inv_pan = pans.first().cloned().unwrap_or_default();
        let staged = ledger_provider.stage_cas_batch(
            portfolio_conn, source, file_name,
            &parsed_stmt.investor_name, &parsed_stmt.investor_email, &inv_pan,
            &min_date, &max_date, pdf_bytes, &mismatches, &enriched_inputs,
        )?;
        return Ok(CasImportOutcome::Staged(staged));
    }

    let summary = ledger_provider.import_cas_batch(
        portfolio_conn,
        file_name,
        &parsed_stmt.investor_name,
        &parsed_stmt.investor_email,
        &min_date,
        &max_date,
        pdf_bytes,
        &enriched_inputs,
        hitl_level,
    )?;
    for target in &summary.pending_targets {
        let mut saved_pages = std::collections::BTreeSet::new();
        for (page_no, img) in crate::cas_ingest::parsers::cli_runner::render_pdf_page_window(
            pdf_bytes, pdf_password, &target.isin, &target.folio_no, &target.tx_date, target.units, target.gross_amount,
        ) {
            saved_pages.insert(page_no);
            let _ = ledger_provider.save_review_snapshot(portfolio_conn, target.tx_id, page_no, "image/jpeg", &img);
        }
        if let Some(ref cp_dt) = target.counterpart_tx_date {
            for (cp_pg, cp_img) in crate::cas_ingest::parsers::cli_runner::render_pdf_page_window(
                pdf_bytes, pdf_password, &target.isin, &target.folio_no, cp_dt, target.units, target.gross_amount,
            ) {
                if saved_pages.insert(cp_pg) {
                    let _ = ledger_provider.save_review_snapshot(portfolio_conn, target.tx_id, cp_pg, "image/jpeg", &cp_img);
                }
            }
        }
    }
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
        let vault = state.vault()?;
        let id_prov = state.identity_provider.as_deref().ok_or("IdentityProvider not configured")?;
        let mut conn = id_prov.open_user_vault(user_id, vault)?;
        self.import_pdf_into_unlocked_vault(state, user_id, &mut conn, file_name, pdf_bytes, pdf_password)
    }

    fn import_pdf_into_unlocked_vault(
        &self,
        state: &crate::state::AppState,
        user_id: &str,
        conn: &mut Connection,
        file_name: &str,
        pdf_bytes: &[u8],
        pdf_password: Option<&str>,
    ) -> Result<crate::state::CasPdfImportStats, String> {
        let nav = state.nav()?;
        let ledger = state.portfolio_ledger()?;
        let id_prov = state.identity_provider.as_deref().ok_or("IdentityProvider not configured")?;
        let (p_name, p_email) = id_prov.get_user_contact(user_id);
        let hitl_lvl = id_prov.get_user_hitl_level(user_id);
        match process_and_import_cams_pdf_with_source(nav, ledger, conn, "imap", file_name, pdf_bytes, pdf_password, &p_name, &p_email, false, &hitl_lvl)? {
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
            CasImportOutcome::Staged(grp) => {
                let _ = state.nav_events_tx.send(serde_json::json!({
                    "kind": "cas_staged", "user_id": user_id,
                    "message": format!("CAS for {} staged for identity confirmation in Action Needed", grp.investor_name)
                }).to_string());
                Ok(crate::state::CasPdfImportStats { total_parsed: grp.staged_tx_count, inserted_count: 0, skipped_duplicates: 0 })
            }
            CasImportOutcome::AutoRejected(who) => {
                tracing::info!(%user_id, investor = %who, "Auto-rejected CAS PDF matching user reject rule");
                Ok(crate::state::CasPdfImportStats::default())
            }
        }
    }
}
