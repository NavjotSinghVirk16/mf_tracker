use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
pub enum Category {
    Equity,
    Debt,
    Hybrid,
    Other,
}

#[derive(Serialize, Debug)]
pub struct FundSummary {
    pub isin: String,                    // e.g., "INF179K01XQ0"
    pub amc_name: String,                // Canonical AMC name from folio/AMFI
    pub fund_name: String,               // e.g., "HDFC Mid-Cap Opp Dir-G"
    pub category: Category,              // e.g., Category::Equity
    pub folio: String,                   // e.g., "11517224 / 19"
    pub is_active: bool,                 // true if active_units > 0.0001, false if fully exited
    pub active_units: f64,               // Remaining units currently held (0.0 for exited funds)
    pub out_of_pocket_invested: f64,     // Net external cash deployed (clamped >= 0.0)
    pub amount_invested: f64, // Remaining FIFO cost basis of active units (0.0 for exited funds)
    pub current_value: f64,   // active_units * Latest NAV (0.0 for exited funds)
    pub unrealised_gain: f64, // current_value - amount_invested
    pub unrealised_gain_pct: f64, // (unrealised_gain / amount_invested) * 100
    pub realised_gain: f64,   // Cumulative profit/loss booked on redemptions/switch-outs
    pub absolute_gain: f64,   // Total gain/loss = unrealised_gain + realised_gain
    pub absolute_gain_pct: f64, // Return % on active invested capital (or total cost sold for exited funds)
    pub xirr: f64,              // Simple return (< threshold) or annualized XIRR (>= threshold)
    pub is_annualized: bool,
    pub holding_days: i64,
    pub todays_gain: f64,       // active_units * (Latest NAV - Yesterday NAV)
    pub todays_change_pct_of_total: f64, // (todays_gain / Total Portfolio Value) * 100
    pub latest_nav_date: Option<String>,
    pub has_partial_history: bool,
    pub partial_history_note: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct DashboardResponse {
    pub funds: Vec<FundSummary>, // Active holdings (sorted by current_value desc)
    pub exited_funds: Vec<FundSummary>, // Fully exited holdings (sorted by absolute realised_gain desc)
    pub overall_out_of_pocket_invested: f64,
    pub overall_invested: f64,
    pub overall_current_value: f64,
    pub overall_unrealised_gain: f64,
    pub overall_realised_gain: f64,
    pub overall_gain: f64, // overall_unrealised_gain + overall_realised_gain
    pub overall_xirr: f64,
    pub overall_is_annualized: bool,
    pub overall_holding_days: i64,
    pub short_horizon_return_mode: String,
    pub zoom_return_mode: String,
    pub overall_todays_gain: f64,
    pub has_partial_history: bool,
    pub has_ambiguous_txs: bool,
}

/// Indian Income Tax classification for a matched FIFO redemption lot.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GainTerm {
    STCG,
    LTCG,
}

/// One matched FIFO lot generated when units are redeemed or switched out.
#[derive(Serialize, Debug, Clone)]
pub struct CapitalGainLot {
    pub financial_year: String, // e.g., "2025-26" (Apr 1 - Mar 31)
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub category: Category,
    pub purchase_date: String, // YYYY-MM-DD (acquisition date of this FIFO tranche)
    pub sale_date: String,     // YYYY-MM-DD (redemption / switch-out date)
    pub holding_days: i64,     // Exact calendar days held (sale_date - purchase_date)
    pub gain_term: GainTerm,   // STCG or LTCG under Indian Income Tax rules
    pub tax_rule_note: String, // e.g., "Equity > 12 months (Sec 112A)"
    pub units_sold: f64,
    pub purchase_nav: f64,
    pub sale_nav: f64,
    pub cost_of_acquisition: f64, // Proportional gross_amount (includes stamp duty)
    pub net_sale_consideration: f64, // Proportional net_amount (after STT)
    pub stt_paid: f64,            // Proportional STT deducted on sale
    pub capital_gain: f64,        // net_sale_consideration - cost_of_acquisition
}

/// Summary totals for a specific Indian Financial Year (or all years combined).
#[derive(Serialize, Debug, Clone, Default)]
pub struct CapitalGainsSummary {
    pub equity_stcg: f64,
    pub equity_ltcg: f64,
    pub debt_stcg: f64,
    pub debt_ltcg: f64,
    pub other_stcg: f64,
    pub other_ltcg: f64,
    pub total_stcg: f64,
    pub total_ltcg: f64,
    pub total_capital_gain: f64,
    pub total_stt_paid: f64,
}

/// Recommended FIFO-safe tax-harvesting tranche for an active equity holding.
///
/// Key FIFO & Tax Safety Guarantees:
/// 1. Only includes tranches whose holding period is ALREADY > 12 months (LTCG-eligible today).
/// 2. Respects FIFO queue order per `(folio, isin)`: if an older lot in the same folio is at a loss
///    or must be redeemed before a profitable LTCG lot, it is accounted for in exact FIFO sequence,
///    and harvesting stops BEFORE touching any `<= 12 month` STCG tranche.
#[derive(Serialize, Debug, Clone)]
pub struct TaxHarvestCandidate {
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub purchase_date: String,       // Acquisition date of this FIFO lot
    pub ltcg_eligible_since: String, // Date when lot crossed 12 months
    pub holding_days: i64,
    pub total_lot_units: f64, // Full units available in this FIFO tranche
    pub suggested_redeem_units: f64, // Exact units to redeem (full or partial lot) to fit remaining exemption limit
    pub is_partial_lot: bool,
    pub purchase_nav: f64,
    pub latest_nav: f64,
    pub cost_basis_of_suggested: f64,
    pub redemption_value_of_suggested: f64,
    pub estimated_ltcg_harvested: f64, // Unrealised LTCG unlocked by redeeming `suggested_redeem_units`
}

/// Complete Indian Equity LTCG Tax-Harvesting Analysis for the current Financial Year.
#[derive(Serialize, Debug, Clone)]
pub struct BlockedLossTranche {
    pub folio: String,
    pub isin: String,
    pub fund_name: String,
    pub purchase_date: String,
    pub holding_days: i64,
    pub underwater_units: f64,
    pub estimated_loss: f64,
    pub unlocked_ltcg_gain: f64,
    pub net_harvestable_gain: f64,
    pub is_opted_in: bool,
}

#[derive(Serialize, Debug, Clone)]
pub struct TaxHarvestingSummary {
    pub current_fy: String,                        // e.g., "2026-27"
    pub annual_ltcg_exemption_limit: f64, // Default Rs. 1,25,000 (Sec 112A) or custom limit
    pub safety_buffer: f64,               // Optional user headroom buffer (default Rs. 0)
    pub already_realised_equity_ltcg_this_fy: f64, // Equity LTCG already booked in `current_fy`
    pub remaining_exemption_headroom: f64, // max(0.0, limit - buffer - already_realised_equity_ltcg_this_fy)
    pub total_eligible_unrealised_ltcg: f64, // Total FIFO-safe unrealised Equity LTCG currently harvestable
    pub recommended_harvest_gain: f64, // Gain harvested by `candidates` (capped at remaining_exemption_headroom)
    pub recommended_redemption_amount: f64, // Total redemption value across `candidates`
    pub unused_headroom_after_harvest: f64, // Remaining exemption left after executing all `candidates`
    pub candidates: Vec<TaxHarvestCandidate>,
    pub blocked_loss_tranches: Vec<BlockedLossTranche>,
    pub notes: Vec<String>,
    pub has_partial_history: bool,
    pub partial_history_note: Option<String>,
}

/// Response returned by `GET /api/capital-gains`.
#[derive(Serialize, Debug)]
pub struct CapitalGainsResponse {
    pub financial_year_filter: Option<String>, // e.g., Some("2026-27") or None for all FYs
    pub available_financial_years: Vec<String>,
    pub summary: CapitalGainsSummary,
    pub lots: Vec<CapitalGainLot>,
    pub tax_harvesting: TaxHarvestingSummary,
    pub has_ambiguous_txs: bool,
    pub reinvest_switch_days: i64,
    pub reinvest_purchase_days: i64,
}

/// Query parameters supported by `GET /api/portfolio-history` for slicing & dicing
/// the performance combo chart across funds, categories, folios, dates, and granularity.
#[derive(serde::Deserialize, Debug, Clone, Default)]
pub struct PortfolioHistoryParams {
    /// Optional start date (`YYYY-MM-DD`). Running balances & XIRR still compute from
    /// inception so filtered windows remain mathematically accurate.
    pub from: Option<String>,
    /// Optional end date (`YYYY-MM-DD`). Defaults to today.
    pub to: Option<String>,
    /// Optional preset period shorthand: `1M`, `3M`, `6M`, `YTD`, `1Y`, `3Y`, `5Y`, `ALL`.
    /// Ignored if explicit `from` is provided.
    pub period: Option<String>,
    /// Comma-separated list of ISINs to include (e.g. `INF179K01XQ0,INF200K01QX4`).
    pub isin: Option<String>,
    /// Comma-separated list of Folio numbers to include (e.g. `11517224 / 19,16902267`).
    pub folio: Option<String>,
    /// Comma-separated list of categories to include (`Equity`, `Debt`, `Hybrid`, `Other`).
    pub category: Option<String>,
    /// `true` = only currently active holdings (`units > 0.0001`), `false` = only exited holdings,
    /// omitted = both active and exited holdings.
    pub active_only: Option<bool>,
    /// Output sampling interval: `daily` (default), `weekly` (Fridays/last trading day of week),
    /// or `monthly` (month-end points).
    pub interval: Option<String>,
}

/// Metadata for each `(folio, isin)` fund matching the current filter,
/// allowing the frontend to populate multi-select fund/category/folio filter dropdowns.
#[derive(Serialize, Debug, Clone)]
pub struct ChartFundOption {
    pub folio: String,
    pub isin: String,
    pub scheme_code: Option<i64>,
    pub fund_name: String,
    pub category: String,
    pub is_active: bool,
    pub current_units: f64,
    pub current_value: f64,
}

/// Single point on the dual-axis combo chart (`Daily Change` bars + `Invested` & `Current Value` lines).
#[derive(Serialize, Debug, Clone)]
pub struct PortfolioHistoryPoint {
    pub date: String,           // YYYY-MM-DD
    pub fy: String,             // e.g. "2026-27"
    pub quarter: String,        // e.g. "2026 Q3" (calendar) or quarter label for slicer
    pub daily_cashflow: f64,    // Net cash inflow/outflow on this date (0 on non-tx days)
    pub invested_amount: f64,   // Cumulative net out-of-pocket capital deployed up to this date
    pub tax_cost_basis: f64,    // Stepped-up active FIFO tax cost basis on this date
    pub current_value: f64,     // Market value of held units on this date
    pub profit_loss: f64,       // current_value - invested_amount
    pub daily_change: f64,      // Market P&L change vs previous trading day (for green/red bars)
    pub daily_change_pct: f64,  // (daily_change / prev_day_value) * 100
    pub absolute_gain_pct: f64, // (profit_loss / invested_amount) * 100
    pub xirr: f64,              // Rolling simple return or annualised XIRR (%) up to this date
    pub is_annualized: bool,
    pub elapsed_days: i64,
    pub update_status: String,  // "All Fund Values Updated" | "Partial Fund NAV" | "Exited All"
}

/// Summary KPIs for the currently sliced/filtered chart view.
#[derive(Serialize, Debug, Clone)]
pub struct PortfolioHistorySummary {
    pub start_date: String,
    pub end_date: String,
    pub total_points: usize,
    pub starting_value: f64,
    pub ending_invested: f64,
    pub ending_tax_cost_basis: f64,
    pub ending_value: f64,
    pub ending_profit_loss: f64,
    pub ending_absolute_gain_pct: f64,
    pub ending_xirr: f64,
    pub ending_is_annualized: bool,
    pub ending_elapsed_days: i64,
    pub short_horizon_return_mode: String,
    pub zoom_return_mode: String,
    pub max_daily_gain: f64,
    pub max_daily_loss: f64,
    pub update_status: String,
    pub nav_status_state: String,
    pub nav_fresh_count: usize,
    pub nav_active_total: usize,
    pub nav_reference_date: Option<String>,
    pub is_nav_up_to_date: bool,
    pub has_partial_history: bool,
    pub has_ambiguous_txs: bool,
    pub default_hurdle_rate_pct: f64,
}

/// Complete payload returned by `GET /api/portfolio-history`.
#[derive(Serialize, Debug)]
pub struct PortfolioHistoryResponse {
    pub applied_interval: String,
    pub summary: PortfolioHistorySummary,
    pub available_funds: Vec<ChartFundOption>,
    pub series: Vec<PortfolioHistoryPoint>,
}
