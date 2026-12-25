use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use tracing::{debug, info, trace};

use crate::auth::open_encrypted_db;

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

pub struct SqlCipherVaultProvider {
    pub data_dir: PathBuf,
}

impl crate::state::VaultProvider for SqlCipherVaultProvider {
    fn init_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String> {
        init_user_portfolio_db(user_portfolio_db_path(&self.data_dir, user_id), hex_key)
    }
    fn open_readonly_vault(&self, user_id: &str, hex_key: &str) -> Result<Connection, String> {
        let db_path = user_portfolio_db_path(&self.data_dir, user_id);
        if !db_path.exists() {
            return Err("Owner has not initialized their portfolio yet".into());
        }
        let conn = open_encrypted_db(&db_path, hex_key)?;
        conn.execute_batch("PRAGMA query_only = ON;")
            .map_err(|e| format!("Read-only PRAGMA failed: {e}"))?;
        Ok(conn)
    }
    fn vault_size_and_delete(&self, user_id: &str, delete: bool) -> u64 {
        let db_path = user_portfolio_db_path(&self.data_dir, user_id);
        let size = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        if delete {
            let _ = fs::remove_file(&db_path);
            let _ = fs::remove_file(format!("{}-wal", db_path.display()));
            let _ = fs::remove_file(format!("{}-shm", db_path.display()));
        }
        size
    }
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

    let path_ref = db_path.as_ref();
    trace!(path = ?path_ref, "Unlocking SQLCipher user portfolio database");
    let conn = open_encrypted_db(path_ref, user_hex_key)?;
    conn.execute_batch(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/003_portfolio_schema.sql"
    )))
    .map_err(|e| format!("Failed applying 003_portfolio_schema.sql: {}", e))?;

    let cols: Vec<String> = {
        let mut stmt = conn.prepare("PRAGMA table_info(transactions);").map_err(|e| e.to_string())?;
        let r = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        r
    };
    if !cols.iter().any(|c| c == "cas_import_id") {
        let _ = conn.execute("ALTER TABLE transactions ADD COLUMN cas_import_id INTEGER;", []);
    }
    let ccols: Vec<String> = {
        let mut cstmt = conn.prepare("PRAGMA table_info(cas_imports);").map_err(|e| e.to_string())?;
        let r = cstmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        r
    };
    if !ccols.iter().any(|c| c == "file_name") {
        let _ = conn.execute("ALTER TABLE cas_imports ADD COLUMN file_name TEXT NOT NULL DEFAULT '';", []);
    }

    Ok(conn)
}

/// Backfills `transactions.scheme_code` (and updates generic `'Other'` categories when resolved)
/// for any rows where `scheme_code IS NULL` by matching `isin` against `amfi_nav.db`'s `schemes` table.
///
/// Prioritizes `'active'` over `'reactivated'` over `'closed'` schemes when multiple AMFI scheme codes
/// reference the same ISIN, and preserves each transaction's distinct `isin` (so two ISINs sharing
/// one scheme code remain isolated by `(folio_no, isin)`).
pub fn backfill_missing_scheme_codes(
    portfolio_conn: &mut Connection,
    nav_conn: &Connection,
) -> Result<usize, String> {
    let mut distinct_stmt = portfolio_conn
        .prepare(
            "
            SELECT DISTINCT UPPER(TRIM(isin))
            FROM transactions
            WHERE scheme_code IS NULL
              AND TRIM(isin) != ''
            ",
        )
        .map_err(|e| format!("Failed querying unmapped ISINs: {}", e))?;

    let unmapped_isins: Vec<String> = distinct_stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("Failed reading unmapped ISINs: {}", e))?
        .filter_map(Result::ok)
        .collect();

    drop(distinct_stmt);

    if unmapped_isins.is_empty() {
        return Ok(0);
    }

    let mut lookup_stmt = nav_conn
        .prepare_cached(
            "
            SELECT scheme_code, category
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
        )
        .map_err(|e| format!("Failed preparing AMFI ISIN lookup: {}", e))?;

    let mut resolved_map: Vec<(String, i64, String)> = Vec::new();
    for isin in unmapped_isins {
        if let Some((code, category)) = lookup_stmt
            .query_row([&isin], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .optional()
            .map_err(|e| format!("AMFI ISIN lookup error for {}: {}", isin, e))?
        {
            resolved_map.push((isin, code, category));
        }
    }

    if resolved_map.is_empty() {
        return Ok(0);
    }

    let tx = portfolio_conn
        .transaction()
        .map_err(|e| format!("Failed starting scheme_code backfill transaction: {}", e))?;

    let mut updated_rows = 0usize;
    {
        let mut update_stmt = tx
            .prepare_cached(
                "
                UPDATE transactions
                SET scheme_code = ?1,
                    category = CASE
                        WHEN (category = '' OR category = 'Other') AND ?2 != '' AND ?2 != 'Other' THEN ?2
                        ELSE category
                    END
                WHERE scheme_code IS NULL
                  AND UPPER(TRIM(isin)) = ?3
                ",
            )
            .map_err(|e| format!("Failed preparing scheme_code update: {}", e))?;

        for (isin, code, category) in resolved_map {
            updated_rows += update_stmt
                .execute(params![code, category, isin])
                .map_err(|e| format!("Failed updating scheme_code for {}: {}", isin, e))?;
        }
    }

    tx.commit()
        .map_err(|e| format!("Failed committing scheme_code backfill: {}", e))?;

    if updated_rows > 0 {
        info!(updated_rows, "Backfilled missing scheme_codes and categories from AMFI DB");
    }
    Ok(updated_rows)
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
    import_cas_transactions_named(conn, "", statement_from, statement_to, raw_pdf_bytes, transactions)
}

pub fn import_cas_transactions_named(
    conn: &mut Connection,
    file_name: &str,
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

        tx.execute(
            "INSERT INTO cas_imports (file_name, statement_from, statement_to, file_hash, inserted_count, skipped_count)
             VALUES (?1, ?2, ?3, ?4, 0, 0)",
            params![file_name.trim(), statement_from, statement_to, file_hash],
        )
        .map_err(|e| format!("Failed creating cas_imports row: {e}"))?;
        let import_id = tx.last_insert_rowid();

        let mut insert_tx = tx
            .prepare_cached(
                "
                INSERT OR IGNORE INTO transactions (
                    folio_id, isin, scheme_code, fund_name, category,
                    tx_date, tx_type, description, units, nav,
                    gross_amount, stamp_duty, stt, net_amount,
                    balance_units, cas_import_id, tx_fingerprint
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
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
                    import_id,
                    fingerprint,
                ])
                .map_err(|e| format!("Transaction insert failed: {}", e))?;

            if rows == 1 {
                inserted_count += 1;
                trace!(
                    folio = %folio_clean,
                    isin = %item.isin,
                    tx_date = %item.tx_date,
                    tx_type = %item.tx_type,
                    units = item.units,
                    "Inserted new CAS transaction"
                );
            } else {
                skipped_duplicates += 1;
                trace!(
                    folio = %folio_clean,
                    isin = %item.isin,
                    tx_date = %item.tx_date,
                    tx_type = %item.tx_type,
                    %fingerprint,
                    "Skipped duplicate CAS transaction"
                );
            }
        }
    }

    let import_id = tx.last_insert_rowid();
    tx.execute(
        "UPDATE cas_imports SET inserted_count = ?1, skipped_count = ?2 WHERE id = ?3",
        params![inserted_count as i64, skipped_duplicates as i64, import_id],
    )
    .map_err(|e| format!("Failed updating cas_imports counts: {}", e))?;

    tx.commit()
        .map_err(|e| format!("Failed committing portfolio transaction: {}", e))?;

    info!(
        %statement_from,
        %statement_to,
        total_parsed = transactions.len(),
        inserted_count,
        skipped_duplicates,
        "Committed CAS import batch to portfolio DB"
    );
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

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ManualTransactionInput {
    pub folio_no: String,
    #[serde(default)]
    pub amc_name: String,
    pub isin: String,
    pub fund_name: String,
    #[serde(default = "default_eq_cat")]
    pub category: String,
    pub tx_date: String,
    pub tx_type: String,
    #[serde(default)]
    pub description: String,
    pub units: f64,
    pub nav: f64,
    pub gross_amount: f64,
    #[serde(default)]
    pub stamp_duty: f64,
    #[serde(default)]
    pub stt: f64,
}

fn default_eq_cat() -> String { "Equity".to_string() }

fn normalize_manual_amounts(inp: &ManualTransactionInput) -> Result<(f64, f64, f64), String> {
    if inp.folio_no.trim().is_empty() || inp.isin.trim().is_empty() || inp.fund_name.trim().is_empty() {
        return Err("Folio, ISIN, and Fund Name are required".to_string());
    }
    if chrono::NaiveDate::parse_from_str(inp.tx_date.trim(), "%Y-%m-%d").is_err() {
        return Err("Date must be YYYY-MM-DD".to_string());
    }
    let t = inp.tx_type.trim().to_ascii_lowercase();
    let is_out = matches!(t.as_str(), "redemption" | "switch-out" | "gift-out" | "transmission-out" | "reversal") || inp.units < 0.0;
    let u_mag = inp.units.abs();
    let g_mag = inp.gross_amount.abs();
    if is_out {
        Ok((-u_mag, -g_mag, -((g_mag - inp.stt.abs()).max(0.0))))
    } else if t == "dividend" {
        Ok((0.0, g_mag, (g_mag - inp.stt.abs()).max(0.0)))
    } else {
        Ok((u_mag, g_mag, (g_mag - inp.stamp_duty.abs()).max(0.0)))
    }
}

pub fn create_manual_transaction(conn: &mut Connection, inp: &ManualTransactionInput) -> Result<i64, String> {
    let (units, gross, net) = normalize_manual_amounts(inp)?;
    let folio_clean = inp.folio_no.trim();
    let amc_clean = if inp.amc_name.trim().is_empty() {
        inp.fund_name.split_whitespace().next().unwrap_or("Manual").to_string()
    } else {
        inp.amc_name.trim().to_string()
    };
    let same_day_occ: usize = conn
        .query_row(
            "SELECT COUNT(*) FROM transactions t JOIN folios f ON f.id = t.folio_id
             WHERE UPPER(TRIM(f.folio_no)) = UPPER(?1) AND UPPER(TRIM(t.isin)) = UPPER(?2)
               AND t.tx_date = ?3 AND UPPER(TRIM(t.tx_type)) = UPPER(?4)",
            params![folio_clean, inp.isin.trim(), inp.tx_date.trim(), inp.tx_type.trim()],

            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0) as usize;
    let fp_item = CasTransactionInput {
        folio_no: folio_clean.to_string(), amc_name: amc_clean.clone(), registrar: String::new(),
        investor_name: String::new(), pan: String::new(), kyc_status: String::new(),
        isin: inp.isin.trim().to_uppercase(), scheme_code: None, fund_name: inp.fund_name.trim().to_string(),
        category: inp.category.trim().to_string(), tx_date: inp.tx_date.trim().to_string(),
        tx_type: inp.tx_type.trim().to_uppercase(), description: inp.description.trim().to_string(),
        units, nav: inp.nav, gross_amount: gross, stamp_duty: inp.stamp_duty.abs(), stt: inp.stt.abs(),
        net_amount: net, balance_units: None,
    };
    let fp = compute_tx_fingerprint(&fp_item, same_day_occ);

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO folios (folio_no, amc_name, registrar, updated_at) VALUES (?1, ?2, 'MANUAL', datetime('now'))
         ON CONFLICT(folio_no, amc_name) DO UPDATE SET updated_at = datetime('now')",
        params![folio_clean, amc_clean],
    ).map_err(|e| format!("Folio upsert failed: {e}"))?;
    let folio_id: i64 = tx.query_row(
        "SELECT id FROM folios WHERE folio_no = ?1 AND amc_name = ?2",
        params![folio_clean, amc_clean], |r| r.get(0),
    ).map_err(|e| format!("Folio lookup failed: {e}"))?;

    tx.execute(
        "INSERT INTO transactions (folio_id, isin, fund_name, category, tx_date, tx_type, description, units, nav, gross_amount, stamp_duty, stt, net_amount, tx_fingerprint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![folio_id, inp.isin.trim().to_uppercase(), inp.fund_name.trim(), inp.category.trim(), inp.tx_date.trim(), inp.tx_type.trim().to_uppercase(), inp.description.trim(), units, inp.nav, gross, inp.stamp_duty.abs(), inp.stt.abs(), net, fp],
    ).map_err(|e| format!("Insert failed: {e}"))?;
    let id = tx.last_insert_rowid();
    tx.commit().map_err(|e| e.to_string())?;
    debug!(tx_id = id, folio = %folio_clean, isin = %inp.isin, tx_date = %inp.tx_date, "Inserted manual transaction");
    Ok(id)
}

pub fn update_transaction(conn: &mut Connection, tx_id: i64, inp: &ManualTransactionInput) -> Result<(), String> {
    let (units, gross, net) = normalize_manual_amounts(inp)?;
    let folio_clean = inp.folio_no.trim();
    let amc_clean = inp.amc_name.trim();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO folios (folio_no, amc_name, registrar, updated_at) VALUES (?1, ?2, 'MANUAL', datetime('now'))
         ON CONFLICT(folio_no, amc_name) DO UPDATE SET updated_at = datetime('now')",
        params![folio_clean, amc_clean],
    ).map_err(|e| format!("Folio upsert failed: {e}"))?;
    let folio_id: i64 = tx.query_row(
        "SELECT id FROM folios WHERE folio_no = ?1 AND amc_name = ?2",
        params![folio_clean, amc_clean], |r| r.get(0),
    ).map_err(|e| format!("Folio lookup failed: {e}"))?;

    let rows = tx.execute(
        "UPDATE transactions SET folio_id=?1, isin=?2, scheme_code=NULL, fund_name=?3, category=?4, tx_date=?5, tx_type=?6, description=?7, units=?8, nav=?9, gross_amount=?10, stamp_duty=?11, stt=?12, net_amount=?13 WHERE id=?14",
        params![folio_id, inp.isin.trim().to_uppercase(), inp.fund_name.trim(), inp.category.trim(), inp.tx_date.trim(), inp.tx_type.trim().to_uppercase(), inp.description.trim(), units, inp.nav, gross, inp.stamp_duty.abs(), inp.stt.abs(), net, tx_id],
    ).map_err(|e| format!("Update failed: {e}"))?;
    if rows == 0 { return Err("Transaction not found".to_string()); }
    tx.commit().map_err(|e| e.to_string())?;
    debug!(tx_id, folio = %folio_clean, isin = %inp.isin, "Updated portfolio transaction");
    Ok(())
}

pub fn delete_transaction(conn: &mut Connection, tx_id: i64) -> Result<(), String> {
    let rows = conn.execute("DELETE FROM transactions WHERE id = ?1", params![tx_id])
        .map_err(|e| format!("Delete failed: {e}"))?;
    if rows == 0 { return Err("Transaction not found".to_string()); }
    debug!(tx_id, "Deleted portfolio transaction");
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct IdentityMismatch {
    pub field: String,
    pub existing_value: String,
    pub cas_value: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CasImportRecordDto {
    pub id: i64,
    pub file_name: String,
    pub statement_from: String,
    pub statement_to: String,
    pub inserted_count: i64,
    pub skipped_count: i64,
    pub active_tx_count: i64,
    pub imported_at: String,
}

pub fn detect_cas_identity_mismatches(
    conn: &Connection,
    profile_name: &str,
    profile_email: &str,
    cas_name: &str,
    cas_email: &str,
    cas_pans: &[String],
) -> Vec<IdentityMismatch> {
    let mut out = Vec::new();
    let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();

    let mut known_names: Vec<String> = Vec::new();
    if !profile_name.trim().is_empty() { known_names.push(profile_name.trim().to_string()); }
    if let Ok(mut st) = conn.prepare("SELECT DISTINCT investor_name FROM folios WHERE TRIM(investor_name) != ''") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            for n in rows.flatten() { if !known_names.iter().any(|x| norm(x) == norm(&n)) { known_names.push(n); } }
        }
    }
    if !cas_name.trim().is_empty() && !known_names.is_empty() && !known_names.iter().any(|n| norm(n) == norm(cas_name)) {
        out.push(IdentityMismatch { field: "Investor Name".into(), existing_value: known_names.join(" / "), cas_value: cas_name.trim().to_string() });
    }
    if !cas_email.trim().is_empty() && !profile_email.trim().is_empty() && norm(cas_email) != norm(profile_email) {
        out.push(IdentityMismatch { field: "Email Address".into(), existing_value: profile_email.trim().to_string(), cas_value: cas_email.trim().to_string() });
    }
    let mut known_pans: Vec<String> = Vec::new();
    if let Ok(mut st) = conn.prepare("SELECT DISTINCT UPPER(TRIM(pan)) FROM folios WHERE TRIM(pan) != ''") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) { known_pans.extend(rows.flatten()); }
    }
    if !known_pans.is_empty() {
        for p in cas_pans {
            let up = p.trim().to_uppercase();
            if !up.is_empty() && !known_pans.contains(&up) {
                out.push(IdentityMismatch { field: "PAN".into(), existing_value: known_pans.join(", "), cas_value: up });
            }
        }
    }
    out
}

pub fn list_cas_imports(conn: &Connection) -> Result<Vec<CasImportRecordDto>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.file_name, c.statement_from, c.statement_to, c.inserted_count, c.skipped_count,
                    (SELECT COUNT(*) FROM transactions t WHERE t.cas_import_id = c.id) AS active_tx_count,
                    c.imported_at
             FROM cas_imports c ORDER BY c.id DESC LIMIT 25",
        )
        .map_err(|e| format!("Failed querying CAS imports: {e}"))?;
    let rows = stmt
        .query_map([], |r| {
            Ok(CasImportRecordDto {
                id: r.get(0)?,
                file_name: r.get(1)?,
                statement_from: r.get(2)?,
                statement_to: r.get(3)?,
                inserted_count: r.get(4)?,
                skipped_count: r.get(5)?,
                active_tx_count: r.get(6)?,
                imported_at: r.get(7)?,
            })
        })
        .map_err(|e| format!("Failed reading CAS imports: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn undo_cas_import_by_id(conn: &mut Connection, import_id: i64) -> Result<(usize, String, String), String> {
    let rec: Option<(String, String)> = conn
        .query_row("SELECT statement_from, statement_to FROM cas_imports WHERE id = ?1", params![import_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| format!("Failed looking up CAS import #{import_id}: {e}"))?;
    let (from_dt, to_dt) = rec.ok_or_else(|| format!("CAS import #{import_id} not found"))?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let deleted = tx.execute("DELETE FROM transactions WHERE cas_import_id = ?1", params![import_id]).map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM cas_imports WHERE id = ?1", params![import_id]).map_err(|e| e.to_string())?;
    let _ = tx.execute("DELETE FROM folios WHERE id NOT IN (SELECT DISTINCT folio_id FROM transactions)", []);
    tx.commit().map_err(|e| e.to_string())?;
    Ok((deleted, from_dt, to_dt))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::derive_sqlcipher_hex_key;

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

    #[test]
    fn test_backfill_missing_scheme_codes_prefers_active_and_handles_dual_isin() {
        let mut port_conn = Connection::open_in_memory().unwrap();
        port_conn
            .execute_batch(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/003_portfolio_schema.sql"
            )))
            .unwrap();

        let nav_conn = Connection::open_in_memory().unwrap();
        nav_conn
            .execute_batch(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/migrations/001_schema.sql"
            )))
            .unwrap();

        // Insert two NFO/IDCW transactions (Payout ISIN + Reinvestment ISIN) when scheme_code was NULL
        let txs = vec![
            CasTransactionInput {
                folio_no: "55555/01".to_string(),
                amc_name: "PPFAS Mutual Fund".to_string(),
                registrar: "CAMS".to_string(),
                investor_name: "Navjot".to_string(),
                pan: "ABCDE1234F".to_string(),
                kyc_status: "OK".to_string(),
                isin: "INF879O01035".to_string(), // IDCW Payout ISIN
                scheme_code: None,
                fund_name: "Parag Parikh Flexi Cap IDCW Payout".to_string(),
                category: "Other".to_string(),
                tx_date: "2026-12-15".to_string(),
                tx_type: "Purchase".to_string(),
                description: "Purchase".to_string(),
                units: 100.0,
                nav: 25.0,
                gross_amount: 2500.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: 2500.0,
                balance_units: Some(100.0),
            },
            CasTransactionInput {
                folio_no: "55555/01".to_string(),
                amc_name: "PPFAS Mutual Fund".to_string(),
                registrar: "CAMS".to_string(),
                investor_name: "Navjot".to_string(),
                pan: "ABCDE1234F".to_string(),
                kyc_status: "OK".to_string(),
                isin: "INF879O01043".to_string(), // IDCW Reinvestment ISIN
                scheme_code: None,
                fund_name: "Parag Parikh Flexi Cap IDCW Reinv".to_string(),
                category: "Other".to_string(),
                tx_date: "2026-12-15".to_string(),
                tx_type: "Purchase".to_string(),
                description: "Purchase".to_string(),
                units: 50.0,
                nav: 25.0,
                gross_amount: 1250.0,
                stamp_duty: 0.0,
                stt: 0.0,
                net_amount: 1250.0,
                balance_units: Some(50.0),
            },
        ];
        import_cas_transactions(&mut port_conn, "2026-12-01", "2026-12-20", b"pdf", &txs).unwrap();

        // Seed an old closed scheme_code and a current active scheme_code sharing the dual ISINs
        nav_conn
            .execute(
                "INSERT INTO schemes (scheme_code, isin_growth, isin_reinv, scheme_name, category, status) VALUES (100001, 'INF879O01035', 'INF879O01043', 'Old Closed Scheme', 'Equity', 'closed')",
                [],
            )
            .unwrap();
        nav_conn
            .execute(
                "INSERT INTO schemes (scheme_code, isin_growth, isin_reinv, scheme_name, category, status) VALUES (122640, 'INF879O01035', 'INF879O01043', 'Active Dual-ISIN Scheme', 'Equity', 'active')",
                [],
            )
            .unwrap();

        let updated = backfill_missing_scheme_codes(&mut port_conn, &nav_conn).unwrap();
        assert_eq!(updated, 2);

        let rows = query_transactions(&port_conn, None, None, None, None, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.scheme_code == Some(122640)));
        assert!(rows.iter().all(|r| r.category == "Equity"));
        // Distinct ISINs remain intact
        assert!(rows.iter().any(|r| r.isin == "INF879O01035"));
        assert!(rows.iter().any(|r| r.isin == "INF879O01043"));
    }

    #[test]
    fn test_manual_tx_crud_reconciliation_and_account_stats() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/003_portfolio_schema.sql"))).unwrap();

        let buy_id = create_manual_transaction(&mut conn, &ManualTransactionInput {
            folio_no: "9001/11".into(), amc_name: "HDFC MF".into(), isin: "INF179K01XQ0".into(),
            fund_name: "HDFC Mid Cap".into(), category: "Equity".into(), tx_date: "2026-01-10".into(),
            tx_type: "Purchase".into(), description: "Manual buy".into(),
            units: 50.0, nav: 200.0, gross_amount: 10000.0, stamp_duty: 0.5, stt: 0.0,
        }).unwrap();

        let sell_id = create_manual_transaction(&mut conn, &ManualTransactionInput {
            folio_no: "9001/11".into(), amc_name: "HDFC MF".into(), isin: "INF179K01XQ0".into(),
            fund_name: "HDFC Mid Cap".into(), category: "Equity".into(), tx_date: "2026-02-10".into(),
            tx_type: "Redemption".into(), description: "Partial sell".into(),
            units: 10.0, nav: 220.0, gross_amount: 2200.0, stamp_duty: 0.0, stt: 0.22,
        }).unwrap();

        let rows = query_transactions(&conn, None, None, None, None, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert!((rows[0].units - (-10.0)).abs() < 1e-6);
        assert!((rows[0].net_amount - (-2199.78)).abs() < 1e-6);

        update_transaction(&mut conn, buy_id, &ManualTransactionInput {
            folio_no: "9001/11".into(), amc_name: "HDFC MF".into(), isin: "INF179K01XQ0".into(),
            fund_name: "HDFC Mid Cap".into(), category: "Equity".into(), tx_date: "2026-01-10".into(),
            tx_type: "Purchase".into(), description: "Edited buy".into(),
            units: 60.0, nav: 200.0, gross_amount: 12000.0, stamp_duty: 0.6, stt: 0.0,
        }).unwrap();

        let stats = get_portfolio_account_stats(&conn).unwrap();
        assert_eq!(stats.total_folios, 1);
        assert_eq!(stats.total_transactions, 2);

        delete_transaction(&mut conn, sell_id).unwrap();
        assert_eq!(query_transactions(&conn, None, None, None, None, None).unwrap().len(), 1);
    }

    #[test]
    fn test_cas_identity_mismatch_and_specific_import_undo() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/003_portfolio_schema.sql"))).unwrap();

        let tx1 = vec![sample_sip("2026-10-05", 50.0, 100.0, 5000.0, 0.25)];
        import_cas_transactions_named(&mut conn, "cas_oct.pdf", "2026-10-01", "2026-10-31", b"pdf1", &tx1).unwrap();

        let ok = detect_cas_identity_mismatches(&conn, "Navjot", "nav@test.com", "navjot", "NAV@TEST.COM", &["ABCDE1234F".into()]);
        assert!(ok.is_empty());

        let warns = detect_cas_identity_mismatches(&conn, "Navjot", "nav@test.com", "Other Person", "other@test.com", &["ZZZZZ9999Z".into()]);
        assert_eq!(warns.len(), 3);

        let tx2 = vec![sample_sip("2026-11-05", 40.0, 105.0, 4200.0, 0.21)];
        import_cas_transactions_named(&mut conn, "cas_nov.pdf", "2026-11-01", "2026-11-30", b"pdf2", &tx2).unwrap();

        let imports = list_cas_imports(&conn).unwrap();
        assert_eq!(imports.len(), 2);
        let nov_id = imports[0].id;
        assert_eq!(imports[0].file_name, "cas_nov.pdf");

        let (deleted, _, _) = undo_cas_import_by_id(&mut conn, nov_id).unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(list_cas_imports(&conn).unwrap().len(), 1);
        assert_eq!(query_transactions(&conn, None, None, None, None, None).unwrap().len(), 1);
    }
}
