use rusqlite::Connection;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct FolioSummaryDto {
    pub folio_no: String, pub amc_name: String, pub investor_name: String, pub pan: String, pub kyc_status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortfolioAccountStats {
    pub total_folios: usize, pub total_transactions: usize, pub total_cas_imports: usize,
    pub last_imported_at: Option<String>, pub folios: Vec<FolioSummaryDto>,
}

pub fn get_portfolio_account_stats(conn: &Connection) -> Result<PortfolioAccountStats, String> {
    let total_transactions = conn.query_row("SELECT COUNT(*) FROM transactions", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize;
    let total_cas_imports = conn.query_row("SELECT COUNT(*) FROM cas_imports", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize;
    let last_imported_at = conn.query_row("SELECT imported_at FROM cas_imports ORDER BY id DESC LIMIT 1", [], |r| r.get::<_, String>(0)).ok().map(|s| crate::utils::utc_db_to_iso(&s));

    let mut stmt = conn.prepare("SELECT folio_no, amc_name, investor_name, pan, kyc_status FROM folios ORDER BY amc_name ASC, folio_no ASC")
        .map_err(|e| format!("Failed preparing folios query: {e}"))?;
    let folios: Vec<FolioSummaryDto> = stmt.query_map([], |r| {
        Ok(FolioSummaryDto { folio_no: r.get(0)?, amc_name: r.get(1)?, investor_name: r.get(2)?, pan: r.get(3)?, kyc_status: r.get(4)? })
    }).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();

    Ok(PortfolioAccountStats { total_folios: folios.len(), total_transactions, total_cas_imports, last_imported_at, folios })
}
