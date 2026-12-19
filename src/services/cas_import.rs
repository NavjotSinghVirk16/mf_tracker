use std::collections::HashMap;
use rusqlite::{Connection, OptionalExtension};

use crate::models::transaction::Transaction;
use crate::parsers::cams_parser::parse_cams_pdf;
use crate::repository::portfolio_repo::{
    import_cas_transactions, CasImportSummary, CasTransactionInput,
};

/// Resolved AMFI scheme metadata looked up from `amfi_nav.db` via ISIN.
#[derive(Debug, Clone)]
struct ResolvedScheme {
    scheme_code: i64,
    amc_name: String,
    category: String,
    canonical_name: String,
}

/// Enriches parsed CAMS `Transaction` rows with `scheme_code`, `amc_name`, and `category`
/// from `amfi_nav.db`, then imports them idempotently into the user's encrypted `portfolio.db`.
///
/// Handles out-of-order and overlapping CAS uploads automatically:
/// - Derives `statement_from` and `statement_to` from the min/max transaction dates
///   (if not explicitly provided).
/// - Deduplicates against existing transactions via `tx_fingerprint` (`INSERT OR IGNORE`).
pub fn process_and_import_cams_pdf(
    nav_conn: &Connection,
    portfolio_conn: &mut Connection,
    pdf_bytes: &[u8],
    pdf_password: Option<&str>,
) -> Result<CasImportSummary, String> {
    // 1. Decrypt and parse the CAMS CAS PDF into raw `Transaction` items
    let parsed_txs = parse_cams_pdf(pdf_bytes, pdf_password)?;

    if parsed_txs.is_empty() {
        return Err("No mutual fund transactions were found in the uploaded CAS PDF".to_string());
    }

    // 2. Cache ISIN -> AMFI metadata lookups so we query `amfi_nav.db` at most once per unique ISIN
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
            description: String::new(),
            units: tx.units,
            nav: tx.nav,
            amount: tx.amount,
            balance_units: None,
        });
    }

    // 3. Batch-insert into the user's encrypted `portfolio.db` (skips existing rows automatically)
    import_cas_transactions(
        portfolio_conn,
        &min_date,
        &max_date,
        pdf_bytes,
        &enriched_inputs,
    )
}

/// Looks up `scheme_code`, `amc_name`, `category`, and `scheme_name` in `amfi_nav.db`
/// matching either `isin_growth` or `isin_reinv`.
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

/// Fallback AMC name guesser if an older/merged ISIN is not found in `amfi_nav.db`.
fn infer_amc_from_fund_name(fund_name: &str) -> String {
    fund_name
        .split_whitespace()
        .next()
        .map(|first| format!("{} Mutual Fund", first))
        .unwrap_or_else(|| "Unknown AMC".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use crate::repository::auth_repo::derive_sqlcipher_hex_key;
    use crate::repository::nav_repo;
    use crate::repository::portfolio_repo::init_user_portfolio_db;

    #[test]
    fn test_end_to_end_cams_pdf_enrichment_and_import() {
        let Ok(pdf_bytes) = fs::read("data/sample_cams.pdf") else {
            println!("Skipping test_end_to_end_cams_pdf_enrichment_and_import (data/sample_cams.pdf not found)");
            return;
        };

        // 1. Open seed/local AMFI DB if present, or an in-memory DB with schema applied
        let nav_conn = if std::path::Path::new("seed_build/amfi_nav.db").exists() {
            nav_repo::init_db("seed_build/amfi_nav.db").expect("Failed opening seed_build/amfi_nav.db")
        } else {
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/001_schema.sql"
            )))
            .unwrap();
            c
        };

        // 2. Create a temporary encrypted user portfolio DB
        let temp_port_db = std::env::temp_dir().join("test_cams_import_portfolio.db");
        let _ = fs::remove_file(&temp_port_db);
        let key = derive_sqlcipher_hex_key("testuser:TestPass123!", b"0123456789abcdef").unwrap();
        let mut port_conn = init_user_portfolio_db(&temp_port_db, &key).unwrap();

        // 3. First import of the CAMS PDF
        let summary1 = process_and_import_cams_pdf(
            &nav_conn,
            &mut port_conn,
            &pdf_bytes,
            Some("N@v111111"),
        )
        .expect("First CAMS PDF import failed");

        println!("First import summary: {:?}", summary1);
        assert!(summary1.inserted_count > 0);
        assert_eq!(summary1.skipped_duplicates, 0);

        // 4. Second import of the SAME CAMS PDF -> 0 inserted, all skipped as duplicates
        let summary2 = process_and_import_cams_pdf(
            &nav_conn,
            &mut port_conn,
            &pdf_bytes,
            Some("N@v111111"),
        )
        .expect("Second duplicate CAMS PDF import failed");

        println!("Second import summary: {:?}", summary2);
        assert_eq!(summary2.inserted_count, 0);
        assert_eq!(summary2.skipped_duplicates, summary1.inserted_count);

        let _ = fs::remove_file(&temp_port_db);
    }
}
