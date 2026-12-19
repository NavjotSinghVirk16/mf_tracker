use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

use crate::models::transaction::Transaction;
use crate::parsers::cams_parser::parse_cams_pdf;
use crate::repository::portfolio_repo::{
    CasImportSummary, CasTransactionInput, import_cas_transactions,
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
            balance_units: tx.balance_units,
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
    use crate::repository::auth_repo::derive_sqlcipher_hex_key;
    use crate::repository::nav_repo;
    use crate::repository::portfolio_repo::init_user_portfolio_db;
    use std::fs;

    #[test]
    fn test_end_to_end_cams_pdf_enrichment_and_import() {
        let Ok(pdf_bytes) = fs::read("data/sample_cams.pdf") else {
            println!(
                "Skipping test_end_to_end_cams_pdf_enrichment_and_import (data/sample_cams.pdf not found)"
            );
            return;
        };

        // 1. Open seed/local AMFI DB if present, or an in-memory DB with schema applied
        let nav_conn = if std::path::Path::new("seed_build/amfi_nav.db").exists() {
            nav_repo::init_db("seed_build/amfi_nav.db")
                .expect("Failed opening seed_build/amfi_nav.db")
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
        let summary1 =
            process_and_import_cams_pdf(&nav_conn, &mut port_conn, &pdf_bytes, Some("N@v111111"))
                .expect("First CAMS PDF import failed");

        println!("First import summary: {:?}", summary1);
        assert!(summary1.inserted_count > 0);
        assert_eq!(summary1.skipped_duplicates, 0);

        // 4. Second import of the SAME CAMS PDF -> 0 inserted, all skipped as duplicates
        let summary2 =
            process_and_import_cams_pdf(&nav_conn, &mut port_conn, &pdf_bytes, Some("N@v111111"))
                .expect("Second duplicate CAMS PDF import failed");

        println!("Second import summary: {:?}", summary2);
        assert_eq!(summary2.inserted_count, 0);
        assert_eq!(summary2.skipped_duplicates, summary1.inserted_count);

        let _ = fs::remove_file(&temp_port_db);
    }

    /// Imports `data/sample_cams.pdf` into `./data/inspect_portfolio.db` (kept on disk so you can
    /// inspect it), exports an unencrypted copy for VS Code's SQLite extension, and displays
    /// sample rows from every table.
    ///
    /// Run with: `cargo test test_inspect_real_portfolio_db -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn test_inspect_real_portfolio_db() {
        let pdf_bytes =
            fs::read("data/sample_cams.pdf").expect("Could not find data/sample_cams.pdf");

        let nav_conn = if std::path::Path::new("seed_build/amfi_nav.db").exists() {
            nav_repo::init_db("seed_build/amfi_nav.db")
                .expect("Failed opening seed_build/amfi_nav.db")
        } else {
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/001_schema.sql"
            )))
            .unwrap();
            c
        };

        fs::create_dir_all("data").unwrap();
        let db_path = std::path::PathBuf::from("data/inspect_portfolio.db");
        let _ = fs::remove_file(&db_path);

        let key = derive_sqlcipher_hex_key("navjot:InspectPass123", b"0123456789abcdef").unwrap();
        let mut port_conn = init_user_portfolio_db(&db_path, &key).unwrap();

        let summary =
            process_and_import_cams_pdf(&nav_conn, &mut port_conn, &pdf_bytes, Some("N@v111111"))
                .expect("CAMS PDF import failed");

        // Export a temporary unencrypted copy so VS Code's SQLite extension can open it visually
        let plain_path = std::path::PathBuf::from("data/inspect_portfolio_plain.db");
        let _ = fs::remove_file(&plain_path);
        port_conn
            .execute_batch(&format!(
                "ATTACH DATABASE '{}' AS plaintext KEY '';
                 SELECT sqlcipher_export('plaintext');
                 DETACH DATABASE plaintext;",
                plain_path.display()
            ))
            .expect("Failed exporting plaintext SQLite copy for VS Code inspection");

        println!("\n=== IMPORT SUMMARY ===");
        println!("{:?}", summary);
        println!("Encrypted DB Path: {}", db_path.display());
        println!("Plaintext VS Code inspection DB: {}", plain_path.display());
        println!("SQLCipher PRAGMA key: PRAGMA key = \"x'{}'\";", key);

        // 1. Show `cas_imports`
        println!("\n=== CAS_IMPORTS ===");
        let mut stmt = port_conn
            .prepare("SELECT id, statement_from, statement_to, inserted_count, skipped_count, imported_at FROM cas_imports")
            .unwrap();
        for row in stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .unwrap()
        {
            println!("  {:?}", row.unwrap());
        }

        // 2. Show `folios`
        let folio_count: i64 = port_conn
            .query_row("SELECT COUNT(*) FROM folios", [], |r| r.get(0))
            .unwrap();
        println!(
            "\n=== FOLIOS (total: {}, showing first 10) ===",
            folio_count
        );
        let mut stmt = port_conn
            .prepare("SELECT id, folio_no, amc_name, registrar FROM folios LIMIT 10")
            .unwrap();
        for row in stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .unwrap()
        {
            println!("  {:?}", row.unwrap());
        }

        // 3. Show `transactions` (first 10)
        println!("\n=== TRANSACTIONS (earliest 10) ===");
        let mut stmt = port_conn
            .prepare(
                "SELECT id, tx_date, isin, scheme_code, category, tx_type, units, nav, amount, fund_name
                 FROM transactions ORDER BY tx_date ASC LIMIT 10",
            )
            .unwrap();
        for row in stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, f64>(6)?,
                    r.get::<_, f64>(7)?,
                    r.get::<_, f64>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })
            .unwrap()
        {
            println!("  {:?}", row.unwrap());
        }

        // 4. Check how many transactions matched an AMFI `scheme_code` vs unmatched
        let matched: i64 = port_conn
            .query_row(
                "SELECT COUNT(*) FROM transactions WHERE scheme_code IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let unmatched: i64 = port_conn
            .query_row(
                "SELECT COUNT(*) FROM transactions WHERE scheme_code IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        println!(
            "\n=== AMFI MATCH STATS ===\nMatched scheme_code: {}, Unmatched (merged/old ISINs): {}",
            matched, unmatched
        );
        let mismatches = crate::repository::portfolio_repo::find_unreconciled_holdings(&port_conn)
            .expect("Reconciliation check failed");
        println!("\n=== RECONCILIATION MISMATCHES: {} ===", mismatches.len());
        for m in &mismatches {
            println!("  {:?}", m);
        }
    }
}
