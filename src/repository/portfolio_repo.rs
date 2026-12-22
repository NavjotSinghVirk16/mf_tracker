use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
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
    pub tx_date: String, // YYYY-MM-DD
    pub tx_type: String, // e.g. PURCHASE, SIP, REDEMPTION, SWITCH_IN, SWITCH_OUT
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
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
pub fn compute_tx_fingerprint(tx: &CasTransactionInput, same_day_occurrence: usize) -> String {
    let canonical = format!(
        "{}|{}|{}|{}|{:.4}|{:.2}|{:.2}|{:.2}#{}",
        tx.folio_no.trim().to_uppercase(),
        tx.isin.trim().to_uppercase(),
        tx.tx_date.trim(),
        tx.tx_type.trim().to_uppercase(),
        tx.units,
        tx.gross_amount,
        tx.stamp_duty,
        tx.stt,
        same_day_occurrence
    );

    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

/// Ingests a batch of parsed CAS transactions idempotently inside a single SQLite transaction.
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
                    tx_date, tx_type, description, units, nav,
                    gross_amount, stamp_duty, stt, net_amount,
                    balance_units, tx_fingerprint
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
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
                "{}|{}|{}|{}|{:.4}|{:.2}|{:.2}|{:.2}",
                folio_clean.to_uppercase(),
                item.isin.trim().to_uppercase(),
                item.tx_date.trim(),
                item.tx_type.trim().to_uppercase(),
                item.units,
                item.gross_amount,
                item.stamp_duty,
                item.stt
            );
            let occ_idx = occurrence_tracker.entry(base_key).or_insert(0);
            let fingerprint = compute_tx_fingerprint(item, *occ_idx);
            *occ_idx += 1;

            // Detect an existing economic event with revised charges/amounts.
            // Do not silently insert a second purchase or redemption.
            let conflict_count: i64 = tx.query_row(
                "SELECT COUNT(*) FROM transactions WHERE folio_id=?1 AND isin=?2 AND tx_date=?3 AND tx_type=?4 AND ABS(units-?5)<0.00005 AND (ABS(gross_amount-?6)>0.005 OR ABS(stamp_duty-?7)>0.005 OR ABS(stt-?8)>0.005)",
                params![folio_id,item.isin.trim().to_uppercase(),item.tx_date.trim(),item.tx_type.trim().to_uppercase(),item.units,item.gross_amount,item.stamp_duty,item.stt],
                |r|r.get(0),
            ).map_err(|e|format!("Conflict check failed: {e}"))?;
            if conflict_count > 0 {
                return Err(format!(
                    "Conflicting financial values for folio {}, ISIN {}, date {}; import rolled back",
                    folio_clean, item.isin, item.tx_date
                ));
            }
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
                    item.gross_amount,
                    item.stamp_duty,
                    item.stt,
                    item.net_amount,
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
/// printed `balance_units`.
#[derive(Debug, Clone)]
pub struct UnreconciledHolding {
    pub folio_no: String,
    pub isin: String,
    pub fund_name: String,
    pub calculated_units: f64,
    pub cas_printed_balance: f64,
}

/// Compares calculated `SUM(units)` against the latest printed `balance_units` from the CAS PDF
/// for every `(folio_id, isin)` holding.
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

#[derive(Debug, Clone, serde::Serialize)]
pub struct TransactionRow {
    pub id: i64,
    pub folio_no: String,
    pub amc_name: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub tx_date: String,
    pub tx_type: String,
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    pub stamp_duty: f64,
    pub stt: f64,
    pub net_amount: f64,
    pub balance_units: Option<f64>,
}

/// Queries user transactions with flexible period (`days`), date range (`from`/`to`),
/// and optional `isin` or `folio` filters, ordered newest first.
pub fn query_transactions(
    conn: &Connection,
    days: Option<i64>,
    from_date: Option<&str>,
    to_date: Option<&str>,
    isin: Option<&str>,
    folio: Option<&str>,
) -> Result<Vec<TransactionRow>, String> {
    let day_modifier = match days {
        Some(d) if d > 0 => Some(format!("-{} days", d)),
        _ => None,
    };

    let mut stmt = conn
        .prepare(
            "
            SELECT
                t.id, f.folio_no, f.amc_name, t.isin, t.scheme_code,
                t.fund_name, t.category, t.tx_date, t.tx_type, t.description,
                t.units, t.nav, t.gross_amount, t.stamp_duty, t.stt, t.net_amount,
                t.balance_units
            FROM transactions t
            JOIN folios f ON f.id = t.folio_id
            WHERE (?1 IS NULL OR t.tx_date >= date('now', ?1))
              AND (?2 IS NULL OR t.tx_date >= ?2)
              AND (?3 IS NULL OR t.tx_date <= ?3)
              AND (?4 IS NULL OR t.isin = UPPER(TRIM(?4)))
              AND (?5 IS NULL OR f.folio_no = TRIM(?5))
            ORDER BY t.tx_date DESC, t.id DESC
            ",
        )
        .map_err(|e| format!("Failed preparing transactions query: {}", e))?;

    let rows = stmt
        .query_map(
            params![day_modifier, from_date, to_date, isin, folio],
            |r| {
                Ok(TransactionRow {
                    id: r.get(0)?,
                    folio_no: r.get(1)?,
                    amc_name: r.get(2)?,
                    isin: r.get(3)?,
                    scheme_code: r.get(4)?,
                    fund_name: r.get(5)?,
                    category: r.get(6)?,
                    tx_date: r.get(7)?,
                    tx_type: r.get(8)?,
                    description: r.get(9)?,
                    units: r.get(10)?,
                    nav: r.get(11)?,
                    gross_amount: r.get(12)?,
                    stamp_duty: r.get(13)?,
                    stt: r.get(14)?,
                    net_amount: r.get(15)?,
                    balance_units: r.get(16)?,
                })
            },
        )
        .map_err(|e| format!("Failed executing transactions query: {}", e))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed reading transaction row: {}", e))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FolioSummaryDto {
    pub folio_no: String,
    pub amc_name: String,
    pub investor_name: String,
    pub pan: String,
    pub kyc_status: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PortfolioAccountStats {
    pub total_folios: usize,
    pub total_transactions: usize,
    pub total_cas_imports: usize,
    pub last_imported_at: Option<String>,
    pub folios: Vec<FolioSummaryDto>,
}

pub fn get_portfolio_account_stats(conn: &Connection) -> Result<PortfolioAccountStats, String> {
    let total_transactions: usize = conn
        .query_row("SELECT COUNT(*) FROM transactions", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;

    let total_cas_imports: usize = conn
        .query_row("SELECT COUNT(*) FROM cas_imports", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0) as usize;

    let last_imported_at: Option<String> = conn
        .query_row(
            "SELECT imported_at FROM cas_imports ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok();

    let mut stmt = conn
        .prepare(
            "SELECT folio_no, amc_name, investor_name, pan, kyc_status FROM folios ORDER BY amc_name ASC, folio_no ASC",
        )
        .map_err(|e| format!("Failed preparing folios query: {}", e))?;

    let folios: Vec<FolioSummaryDto> = stmt
        .query_map([], |r| {
            Ok(FolioSummaryDto {
                folio_no: r.get(0)?,
                amc_name: r.get(1)?,
                investor_name: r.get(2)?,
                pan: r.get(3)?,
                kyc_status: r.get(4)?,
            })
        })
        .map_err(|e| format!("Failed reading folios: {}", e))?
        .filter_map(Result::ok)
        .collect();

    Ok(PortfolioAccountStats {
        total_folios: folios.len(),
        total_transactions,
        total_cas_imports,
        last_imported_at,
        folios,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::auth_repo::derive_sqlcipher_hex_key;

    fn sample_sip(
        date: &str,
        units: f64,
        nav: f64,
        gross: f64,
        stamp_duty: f64,
    ) -> CasTransactionInput {
        let net = ((gross - stamp_duty) * 100.0).round() / 100.0;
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
            tx_type: "SIP".to_string(),
            description: "Systematic Investment".to_string(),
            units,
            nav,
            gross_amount: gross,
            stamp_duty,
            stt: 0.0,
            net_amount: net,
            balance_units: None,
        }
    }

    fn sample_redemption(
        date: &str,
        units: f64,
        nav: f64,
        gross: f64,
        stt: f64,
    ) -> CasTransactionInput {
        let net = -(((gross.abs() - stt) * 100.0).round() / 100.0);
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
            tx_type: "Redemption".to_string(),
            description: "Redemption".to_string(),
            units,
            nav,
            gross_amount: gross,
            stamp_duty: 0.0,
            stt,
            net_amount: net,
            balance_units: None,
        }
    }

    #[test]
    fn test_out_of_order_overlapping_cas_imports_with_fees_and_encryption() {
        let db_path = std::env::temp_dir().join("test_encrypted_portfolio_fees.db");
        let _ = fs::remove_file(&db_path);

        let key = derive_sqlcipher_hex_key("navjot:SecretPass123", b"0123456789abcdef").unwrap();
        let mut conn = init_user_portfolio_db(&db_path, &key)
            .expect("Failed to initialize encrypted user portfolio DB");

        // Step 1: User FIRST uploads a recent CAS covering Oct 2026 - Nov 2026
        let recent_cas = vec![
            sample_sip("2026-10-05", 52.1078, 95.95, 5000.00, 0.25),
            sample_sip("2026-11-05", 51.8377, 96.45, 5000.00, 0.25),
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
        // Includes 2 older SIPs, 2 overlapping SIPs, and 1 Redemption with STT
        let full_cas = vec![
            sample_sip("2026-08-05", 54.0514, 92.50, 5000.00, 0.25),
            sample_sip("2026-09-05", 53.1888, 94.00, 5000.00, 0.25),
            sample_sip("2026-10-05", 52.1078, 95.95, 5000.00, 0.25), // duplicate
            sample_sip("2026-11-05", 51.8377, 96.45, 5000.00, 0.25), // duplicate
            sample_redemption("2026-12-05", -20.6186, 97.00, -2000.00, 0.02), // new redemption with STT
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
        assert_eq!(
            summary2.inserted_count, 3,
            "Should insert Aug, Sep, and Dec transactions"
        );
        assert_eq!(
            summary2.skipped_duplicates, 2,
            "Should skip Oct and Nov duplicates"
        );

        // Verify stored gross, stamp_duty, stt, and net amounts via query_transactions
        let rows = query_transactions(&conn, None, None, None, Some("INF879O01027"), None)
            .expect("Failed querying transactions");
        assert_eq!(rows.len(), 5);

        // Newest row first (2026-12-05 Redemption)
        assert_eq!(rows[0].tx_date, "2026-12-05");
        assert!((rows[0].gross_amount - (-2000.00)).abs() < 1e-6);
        assert!((rows[0].stt - 0.02).abs() < 1e-6);
        assert!((rows[0].net_amount - (-1999.98)).abs() < 1e-6);

        // Earliest row last (2026-08-05 SIP)
        assert_eq!(rows[4].tx_date, "2026-08-05");
        assert!((rows[4].gross_amount - 5000.00).abs() < 1e-6);
        assert!((rows[4].stamp_duty - 0.25).abs() < 1e-6);
        assert!((rows[4].net_amount - 4999.75).abs() < 1e-6);

        drop(conn);

        // Step 3: Verify SQLCipher encryption blocks access with a wrong password key
        let wrong_key =
            derive_sqlcipher_hex_key("navjot:WrongPassword", b"0123456789abcdef").unwrap();
        assert!(
            init_user_portfolio_db(&db_path, &wrong_key).is_err(),
            "Opening portfolio DB with wrong user password must fail"
        );

        let _ = fs::remove_file(&db_path);
    }
}
