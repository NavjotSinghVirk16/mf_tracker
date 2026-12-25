use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;
use tracing::{debug, debug_span, trace, warn};

use crate::cas_ingest::parsers::casparser_adapter::parse_cas_pdf;
use crate::cas_ingest::repository::cas_store::{
    CasImportSummary, CasTransactionInput, IdentityMismatch, detect_cas_identity_mismatches,
    import_cas_transactions_named,
};


pub enum CasImportOutcome {
    Imported(CasImportSummary),
    MismatchWarning(Vec<IdentityMismatch>),
}

#[derive(Debug, Clone)]
struct ResolvedScheme {
    scheme_code: i64,
    amc_name: String,
    category: String,
    canonical_name: String,
}

pub fn process_and_import_cams_pdf(
    nav_conn: &Connection,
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

    let mut isin_cache: HashMap<String, Option<ResolvedScheme>> = HashMap::new();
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
            let found = lookup_scheme_by_isin(nav_conn, &isin_clean);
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

    debug!(
        %min_date,
        %max_date,
        distinct_isins = isin_cache.len(),
        enriched_txs = enriched_inputs.len(),
        "Completed CAS scheme enrichment; persisting to portfolio DB"
    );
    let summary = import_cas_transactions_named(
        portfolio_conn,
        file_name,
        &min_date,
        &max_date,
        pdf_bytes,
        &enriched_inputs,
    )?;
    Ok(CasImportOutcome::Imported(summary))
}

fn lookup_scheme_by_isin(nav_conn: &Connection, isin: &str) -> Option<ResolvedScheme> {
    if isin.is_empty() {
        return None;
    }

    nav_conn
        .query_row(
            "
            SELECT scheme_code, amc_name, category, scheme_name
            FROM schemes
            WHERE isin_growth = ?1 OR isin_reinv = ?1
            ORDER BY
                CASE status
                    WHEN 'active' THEN 0
                    WHEN 'reactivated' THEN 1
                    ELSE 2
                END ASC,
                updated_at DESC
            LIMIT 1
            ",
            [isin],
            |r| {
                Ok(ResolvedScheme {
                    scheme_code: r.get(0)?,
                    amc_name: r.get(1)?,
                    category: r.get(2)?,
                    canonical_name: r.get(3)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
}

fn infer_amc_from_fund_name(fund_name: &str) -> String {
    fund_name
        .split_whitespace()
        .next()
        .map(|first| format!("{} Mutual Fund", first))
        .unwrap_or_else(|| "Unknown AMC".to_string())
}
