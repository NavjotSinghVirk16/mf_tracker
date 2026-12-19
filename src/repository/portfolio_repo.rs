use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::repository::auth_repo::open_encrypted_db;

/// Input struct representing a parsed CAMS/KFintech CAS transaction ready for ingestion.
#[derive(Debug, Clone)]
pub struct CasTransactionInput {
    pub folio_no: String,
    pub amc_name: String,
    pub registrar: String,
    pub investor_name: String,
    pub pan: String,
    pub kyc_status: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub tx_date: String,       // YYYY-MM-DD
    pub tx_type: String,       // e.g. PURCHASE, SIP, REDEMPTION, SWITCH_IN, SWITCH_OUT, STAMP_DUTY
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub amount: f64,
    pub balance_units: Option<f64>,
}

/// Summary returned after importing a CAS statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CasImportSummary {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

/// Resolves the per-user SQLCipher database path: `<data_dir>/users/portfolio_<safe_user_id>.db`.
pub fn user_portfolio_db_path<P: AsRef<Path>>(data_dir: P, user_id: &str) -> PathBuf {
    let safe_name: String = user_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    data_dir
        .as_ref()
        .join("users")
        .join(format!("portfolio_{}.db", safe_name))
}

/// Opens (or creates) a user's SQLCipher-encrypted portfolio database using their derived hex key
/// and applies `migrations/003_portfolio_schema.sql`.
pub fn init_user_portfolio_db<P: AsRef<Path>>(
    db_path: P,
    user_hex_key: &str,
) -> Result<Connection, String> {
    if let Some(parent) = db_path.as_ref().parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating user DB directory: {}", e))?;
    }

    let conn = open_encrypted_db(db_path, user_hex_key)?;
    conn.execute_batch(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/003_portfolio_schema.sql"
    )))
    .map_err(|e| format!("Failed applying 003_portfolio_schema.sql: {}", e))?;

    Ok(conn)
}

/// Computes a deterministic SHA-256 fingerprint for a transaction.
///
/// Why `same_day_occurrence` is included:
/// - If a user uploads overlapping CAS PDFs (e.g., Oct–Dec 2026 first, then Apr 2018–Dec 2026 later),
///   identical transactions produce the exact same fingerprint (`#0`) and are skipped via `INSERT OR IGNORE`.
/// - If a single CAS PDF legitimately contains two identical SIP tranches on the exact same day,
///   they receive `#0` and `#1` within that statement and are both preserved.
pub fn compute_tx_fingerprint(tx: &CasTransactionInput, same_day_occurrence: usize) -> String {
    let canonical = format!(
        "{}|{}|{}|{}|{:.4}|{:.2}#{}",
        tx.folio_no.trim().to_uppercase(),
        tx.isin.trim().to_uppercase(),
        tx.tx_date.trim(),
        tx.tx_type.trim().to_uppercase(),
        tx.units,
        tx.amount,
        same_day_occurrence
    );

    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

/// Ingests a batch of parsed CAS transactions idempotently inside a single SQLite transaction.
/// Works regardless of the chronological order in which CAS statements are uploaded.
pub fn import_cas_transactions(
    conn: &mut Connection,
    statement_from: &str,
    statement_to: &str,
    raw_pdf_bytes: &[u8],
    transactions: &[CasTransactionInput],
) -> Result<CasImportSummary, String> {
    let mut file_hasher = Sha256::new();
    file_hasher.update(raw_pdf_bytes);
    let file_hash = hex::encode(file_hasher.finalize());

    let tx = conn
        .transaction()
        .map_err(|e| format!("Failed starting portfolio transaction: {}", e))?;

    let mut inserted_count = 0usize;
    let mut skipped_duplicates = 0usize;

    // Track occurrence count per (folio, isin, date, type, units, amount) within this CAS statement
    let mut occurrence_tracker: HashMap<String, usize> = HashMap::new();

    {
        let mut upsert_folio = tx
            .prepare_cached(
                "
                INSERT INTO folios (folio_no, amc_name, registrar, investor_name, pan, kyc_status, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, datetime('now'))
                ON CONFLICT(folio_no, amc_name) DO UPDATE SET
                    registrar     = CASE WHEN excluded.registrar     != '' THEN excluded.registrar     ELSE folios.registrar     END,
                    investor_name = CASE WHEN excluded.investor_name != '' THEN excluded.investor_name ELSE folios.investor_name END,
                    pan           = CASE WHEN excluded.pan           != '' THEN excluded.pan           ELSE folios.pan           END,
                    kyc_status    = CASE WHEN excluded.kyc_status    != '' THEN excluded.kyc_status    ELSE folios.kyc_status    END,
                    updated_at    = datetime('now')
                ",
            )
            .map_err(|e| e.to_string())?;

        let mut select_folio_id = tx
            .prepare_cached("SELECT id FROM folios WHERE folio_no = ?1 AND amc_name = ?2")
            .map_err(|e| e.to_string())?;

        let mut insert_tx = tx
            .prepare_cached(
                "
                INSERT OR IGNORE INTO transactions (
                    folio_id, isin, scheme_code, fund_name, category,
                    tx_date, tx_type, description, units, nav, amount, balance_units, tx_fingerprint
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                ",
            )
            .map_err(|e| e.to_string())?;

        for item in transactions {
            let folio_clean = item.folio_no.trim();
            let amc_clean = item.amc_name.trim();

            upsert_folio
                .execute(params![
                    folio_clean,
                    amc_clean,
                    item.registrar.trim(),
                    item.investor_name.trim(),
                    item.pan.trim(),
                    item.kyc_status.trim(),
                ])
                .map_err(|e| format!("Folio upsert failed: {}", e))?;

            let folio_id: i64 = select_folio_id
                .query_row(params![folio_clean, amc_clean], |r| r.get(0))
                .map_err(|e| format!("Failed fetching folio_id: {}", e))?;

            let base_key = format!(
                "{}|{}|{}|{}|{:.4}|{:.2}",
                folio_clean.to_uppercase(),
                item.isin.trim().to_uppercase(),
                item.tx_date.trim(),
                item.tx_type.trim().to_uppercase(),
                item.units,
                item.amount
            );
            let occ_idx = occurrence_tracker.entry(base_key).or_insert(0);
            let fingerprint = compute_tx_fingerprint(item, *occ_idx);
            *occ_idx += 1;

            let rows = insert_tx
                .execute(params![
                    folio_id,
                    item.isin.trim().to_uppercase(),
                    item.scheme_code,
                    item.fund_name.trim(),
                    item.category.trim(),
                    item.tx_date.trim(),
                    item.tx_type.trim().to_uppercase(),
                    item.description.trim(),
                    item.units,
                    item.nav,
                    item.amount,
                    item.balance_units,
                    fingerprint,
                ])
                .map_err(|e| format!("Transaction insert failed: {}", e))?;

            if rows == 1 {
                inserted_count += 1;
            } else {
                skipped_duplicates += 1;
            }
        }
    }

    tx.execute(
        "
        INSERT INTO cas_imports (statement_from, statement_to, file_hash, inserted_count, skipped_count)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ",
        params![
            statement_from,
            statement_to,
            file_hash,
            inserted_count as i64,
            skipped_duplicates as i64
        ],
    )
    .map_err(|e| format!("Failed recording cas_imports audit row: {}", e))?;

    tx.commit()
        .map_err(|e| format!("Failed committing portfolio transaction: {}", e))?;

    Ok(CasImportSummary {
        total_parsed: transactions.len(),
        inserted_count,
        skipped_duplicates,
    })
}

/// Represents a folio + scheme holding where `SUM(units)` differs from the CAS statement's
/// printed `balance_units` (usually caused by a skipped PDF line such as a bonus/split or stamp duty).
#[derive(Debug, Clone)]
pub struct UnreconciledHolding {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub calculated_units: f64,
    pub cas_printed_balance: f64,
}

/// Compares calculated `SUM(units)` against the latest printed `balance_units` from the CAS PDF
/// for every `(folio_id, isin)` holding. Returns an empty `Vec` if everything reconciles cleanly.
pub fn find_unreconciled_holdings(conn: &Connection) -> Result<Vec<UnreconciledHolding>, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT
                f.folio_no,
                t.isin,
                t.fund_name,
                ROUND(SUM(t.units), 4) AS calculated_units,
                ROUND((
                    SELECT t2.balance_units
                    FROM transactions t2
                    WHERE t2.folio_id = t.folio_id AND t2.isin = t.isin
                    ORDER BY t2.tx_date DESC, t2.id DESC
                    LIMIT 1
                ), 4) AS cas_printed_balance
            FROM transactions t
            JOIN folios f ON f.id = t.folio_id
            GROUP BY t.folio_id, t.isin
            HAVING cas_printed_balance IS NOT NULL
               AND ABS(calculated_units - cas_printed_balance) > 0.001
            ",
        )
        .map_err(|e| format!("Failed preparing reconciliation query: {}", e))?;

    let rows = stmt
        .query_map([], |r| {
            Ok(UnreconciledHolding {
                folio_no: r.get(0)?,
                isin: r.get(1)?,
                fund_name: r.get(2)?,
                calculated_units: r.get(3)?,
                cas_printed_balance: r.get(4)?,
            })
        })
        .map_err(|e| format!("Failed running reconciliation query: {}", e))?;

    let mut mismatches = Vec::new();
    for row in rows {
        mismatches.push(row.map_err(|e| format!("Row read error: {}", e))?);
    }
    Ok(mismatches)
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::auth_repo::derive_sqlcipher_hex_key;

    fn sample_tx(date: &str, tx_type: &str, units: f64, nav: f64, amount: f64) -> CasTransactionInput {
        CasTransactionInput {
            folio_no: "10293847/56".to_string(),
            amc_name: "PPFAS Mutual Fund".to_string(),
            registrar: "CAMS".to_string(),
            investor_name: "Navjot".to_string(),
            pan: "ABCDE1234F".to_string(),
            kyc_status: "KYC OK".to_string(),
            isin: "INF879O01027".to_string(),
            scheme_code: Some(122639),
            fund_name: "Parag Parikh Flexi Cap Fund - Direct Plan - Growth".to_string(),
            category: "Equity".to_string(),
            tx_date: date.to_string(),
            tx_type: tx_type.to_string(),
            description: "Systematic Investment".to_string(),
            units,
            nav,
            amount,
            balance_units: None,
        }
    }

    #[test]
    fn test_out_of_order_overlapping_cas_imports_and_encryption() {
        let db_path = std::env::temp_dir().join("test_encrypted_portfolio.db");
        let _ = fs::remove_file(&db_path);

        let key = derive_sqlcipher_hex_key("navjot:SecretPass123", b"0123456789abcdef").unwrap();
        let mut conn = init_user_portfolio_db(&db_path, &key)
            .expect("Failed to initialize encrypted user portfolio DB");

        // Step 1: User FIRST uploads a recent CAS covering Oct 2026 - Nov 2026 (2 transactions)
        let recent_cas = vec![
            sample_tx("2026-10-05", "SIP", 52.1104, 95.95, 5000.00),
            sample_tx("2026-11-05", "SIP", 51.8403, 96.45, 5000.00),
        ];
        let summary1 = import_cas_transactions(
            &mut conn,
            "2026-10-01",
            "2026-11-30",
            b"recent_cas_pdf_bytes",
            &recent_cas,
        )
        .expect("First recent CAS import failed");

        assert_eq!(summary1.inserted_count, 2);
        assert_eq!(summary1.skipped_duplicates, 0);

        // Step 2: User LATER uploads a full historical CAS covering Aug 2026 - Dec 2026
        // Contains 2 older transactions (Aug, Sep), the 2 overlapping ones (Oct, Nov), and 1 newer one (Dec)
        let full_cas = vec![
            sample_tx("2026-08-05", "SIP", 54.0541, 92.50, 5000.00),
            sample_tx("2026-09-05", "SIP", 53.1915, 94.00, 5000.00),
            sample_tx("2026-10-05", "SIP", 52.1104, 95.95, 5000.00), // duplicate
            sample_tx("2026-11-05", "SIP", 51.8403, 96.45, 5000.00), // duplicate
            sample_tx("2026-12-05", "SIP", 51.5464, 97.00, 5000.00), // new
        ];
        let summary2 = import_cas_transactions(
            &mut conn,
            "2026-08-01",
            "2026-12-20",
            b"full_cas_pdf_bytes",
            &full_cas,
        )
        .expect("Second overlapping historical CAS import failed");

        assert_eq!(summary2.total_parsed, 5);
        assert_eq!(summary2.inserted_count, 3, "Should insert Aug, Sep, and Dec transactions");
        assert_eq!(summary2.skipped_duplicates, 2, "Should skip Oct and Nov duplicates");

        // Verify total rows in DB = 5 (no duplicates, ordered cleanly by date)
        let total_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total_rows, 5);

        drop(conn);

        // Step 3: Verify SQLCipher encryption blocks access with a wrong password key
        let wrong_key = derive_sqlcipher_hex_key("navjot:WrongPassword", b"0123456789abcdef").unwrap();
        assert!(
            init_user_portfolio_db(&db_path, &wrong_key).is_err(),
            "Opening portfolio DB with wrong user password must fail"
        );

        let _ = fs::remove_file(&db_path);
    }
}
