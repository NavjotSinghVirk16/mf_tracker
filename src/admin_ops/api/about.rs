use crate::state::AuthenticatedUser;
use axum::Json;
use serde::Serialize;

#[derive(Serialize)]
pub struct UiRuntimeConfigResponse {
    pub min_from_date: String,
    pub copy_prompt_limit: usize,
    pub default_hurdle_rate_pct: f64,
    pub reinvest_switch_days: i64,
    pub reinvest_purchase_days: i64,
    pub default_sec_112a_limit: f64,
    pub min_password_length: usize,
}

pub async fn get_ui_runtime_config() -> Json<UiRuntimeConfigResponse> {
    let auth_cfg = crate::auth::config::AuthModuleConfig::load();
    let browser_cfg = crate::browser_auto::config::BrowserAutoConfig::load();
    let ai_cfg = crate::ai_assistant::config::AiAssistantConfig::load();
    let port_cfg = crate::portfolio::config::PortfolioConfig::load();
    Json(UiRuntimeConfigResponse {
        min_from_date: browser_cfg.min_from_date,
        copy_prompt_limit: ai_cfg.copy_prompt_limit.max(1),
        default_hurdle_rate_pct: port_cfg.default_hurdle_rate_pct,
        reinvest_switch_days: port_cfg.reinvest_switch_days.max(0),
        reinvest_purchase_days: port_cfg.reinvest_purchase_days.max(0),
        default_sec_112a_limit: port_cfg.default_sec_112a_limit,
        min_password_length: auth_cfg.min_password_length.max(6),
    })
}

#[derive(Serialize)]
pub struct DependencyCredit {
    pub name: &'static str,
    pub license: &'static str,
    pub role: &'static str,
}

#[derive(Serialize)]
pub struct AboutMetadataResponse {
    pub name: &'static str,
    pub version: &'static str,
    pub repository: &'static str,
    pub server_tz: String,
    pub license_title: &'static str,
    pub copyright: &'static str,
    pub license_summary: &'static str,
    pub architecture_summary: &'static str,
    pub dependencies: Vec<DependencyCredit>,
    pub disclaimers: Vec<&'static str>,
}

pub async fn get_about_metadata(_auth: AuthenticatedUser) -> Json<AboutMetadataResponse> {
    let server_tz = crate::utils::configured_tz().name().to_string();
    Json(AboutMetadataResponse {
        name: "MF Tracker",
        version: env!("CARGO_PKG_VERSION"),
        repository: "NavjotSinghVirk16/mf_tracker",
        server_tz,
        license_title: "Proprietary — All Rights Reserved",
        copyright: "Copyright (c) 2026 Navjot Singh Virk. All Rights Reserved.",
        license_summary: "Unauthorized copying, modification, distribution, sublicensing, or commercial use of this Software, via any medium, is strictly prohibited without prior written permission from the copyright holder.",
        architecture_summary: "Self-hosted Indian Mutual Fund Portfolio & Tax Tracker powered by Rust (Axum), per-user SQLCipher AES-256 encrypted vaults, automated AMFI NAV sync, and zero-build ES-module analytics.",
        dependencies: vec![
            DependencyCredit { name: "Axum & Tower-HTTP", license: "MIT", role: "Async HTTP router, SSE streaming & security middleware" },
            DependencyCredit { name: "Rusqlite & SQLCipher", license: "MIT / BSD-3-Clause", role: "AES-256 encrypted per-user vaults & WAL NAV store" },
            DependencyCredit { name: "Tokio & Rustls", license: "MIT / Apache-2.0", role: "Async runtime & TLS IMAP mailback client" },
            DependencyCredit { name: "rust_xlsxwriter", license: "MIT / Apache-2.0", role: "Daily portfolio ledger .xlsx export with live Excel formulas" },
            DependencyCredit { name: "chromiumoxide", license: "MIT / Apache-2.0", role: "Pure-Rust CDP automation for CAMS CAS portal requests" },
            DependencyCredit { name: "casparser", license: "MIT", role: "CAMS & KFintech Consolidated Account Statement PDF parser" },
            DependencyCredit { name: "Apache ECharts & Tailwind CSS", license: "Apache-2.0 / MIT", role: "Interactive dual-axis performance charts & responsive UI" },
        ],
        disclaimers: vec![
            "Informational Use Only: Portfolio valuations, XIRR/return percentages, FIFO capital gains (Sec 111A, Sec 112A, Sec 50AA), and Section 112A tax-harvesting suggestions are automated computational estimates and do not constitute certified tax, legal, or financial advice.",
            "Verify Before Filing: Always cross-check capital gains statements, grandfathering rules, surcharge/cess slabs, and redemption quantities against official CAMS/KFintech statements and consult a qualified Chartered Accountant before filing Income Tax Returns.",
            "Self-Hosted Security: Vault encryption relies on your chosen account password and server ADMIN_PASSWORD. Maintain encrypted backups of your DATA_DIR directory.",
        ],
    })
}
