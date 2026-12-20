use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

use crate::parsers::cams_parser::parse_cams_pdf;
use crate::repository::portfolio_repo::{
    CasImportSummary, CasTransactionInput, import_cas_transactions,
};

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
    pdf_bytes: &[u8],
    pdf_password: Option<&str>,
) -> Result<CasImportSummary, String> {
    let parsed_txs = parse_cams_pdf(pdf_bytes, pdf_password)?;

    if parsed_txs.is_empty() {
        return Err("No mutual fund transactions were found in the uploaded CAS PDF".to_string());
    }

    let mut isin_cache: HashMap<String, Option<ResolvedScheme>> = HashMap::new();
    let mut enriched_inputs: Vec<CasTransactionInput> = Vec::with_capacity(parsed_txs.len());

    let mut min_date = parsed_txs[0].tx_date.clone();
    let mut max_date = parsed_txs[0].tx_date.clone();

    for tx in &parsed_txs {
        if tx.tx_date < min_date {
            min_date = tx.tx_date.clone();
        }
        if tx.tx_date > max_date {
            max_date = tx.tx_date.clone();
        }

        let isin_clean = tx.isin.trim().to_uppercase();
        let resolved = isin_cache
            .entry(isin_clean.clone())
            .or_insert_with(|| lookup_scheme_by_isin(nav_conn, &isin_clean));

        let (scheme_code, amc_name, category, fund_name) = match resolved {
            Some(meta) => (
                Some(meta.scheme_code),
                meta.amc_name.clone(),
                meta.category.clone(),
                if tx.fund_name.trim().is_empty() {
                    meta.canonical_name.clone()
                } else {
                    tx.fund_name.trim().to_string()
                },
            ),
            None => (
                None,
                infer_amc_from_fund_name(&tx.fund_name),
                "Other".to_string(),
                tx.fund_name.trim().to_string(),
            ),
        };

        enriched_inputs.push(CasTransactionInput {
            folio_no: tx.folio.clone(),
            amc_name,
            registrar: "CAMS/KFINTECH".to_string(),
            investor_name: String::new(),
            pan: String::new(),
            kyc_status: String::new(),
            isin: isin_clean,
            scheme_code,
            fund_name,
            category,
            tx_date: tx.tx_date.clone(),
            tx_type: tx.tx_type.clone(),
            description: tx.description.clone(),
            units: tx.units,
            nav: tx.nav,
            gross_amount: tx.gross_amount,
            stamp_duty: tx.stamp_duty,
            stt: tx.stt,
            net_amount: tx.net_amount,
            balance_units: tx.balance_units,
        });
    }

    import_cas_transactions(
        portfolio_conn,
        &min_date,
        &max_date,
        pdf_bytes,
        &enriched_inputs,
    )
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

