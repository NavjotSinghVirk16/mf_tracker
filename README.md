# MF Tracker — Self-Hosted Indian Mutual Fund Portfolio & Tax Tracker

A lightweight, encrypted Indian mutual fund portfolio tracker built in Rust with:
- Automated AMFI NAV sync (`10:30 AM IST` & `11:45 PM IST` + startup sweep + 100-day scheme lifecycle)
- CAMS & KFintech CAS PDF parser (`casparser`) with identity-mismatch protection
- FIFO Capital Gains (`Sec 111A` / `Sec 112A` / `Sec 50AA`) & ₹1.25L LTCG Tax-Harvesting calculator
- Daily portfolio valuation ledger export (`.xlsx`) with live Excel formulas & rolling XIRR
- Interactive dual-axis performance chart, mobile-first Web UI & SQLCipher AES-256 per-user vaults

## Quick Start with Docker

1. **Download setup files (`Dockerfile`, `docker-compose.yml`, `sample.env` -> `.env`):**
   ```bash
   mkdir -p mf_tracker && cd mf_tracker
   curl -fssL https://https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/Dockerfile -o Dockerfile
   curl -fssL https://https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/docker-compose.yml -o docker-compose.yml
   curl -fssL https://https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/sample.env -o .env
   ```
2. **Edit `.env`** and set a strong `ADMIN_USER` and `ADMIN_PASSWORD` (encrypts `auth.db`), ensure `docker network create virk` exists, then build and start:
   ```bash
   docker compose build --no-cache && docker compose up -d
   ```
3. **Open `http://<your-server-ip>:8077`**, register your first account (auto-promoted to **Administrator**), and upload your CAS PDF.

## Updating to a Newer Release

```bash
docker compose build --no-cache && docker compose up -d
```
- **UI (`static`):** Auto-updates when `OVERWRITE_STATIC=true` in `.env` (set `false` to preserve custom UI edits).
- **Configs (`config/*.json`):** Existing JSON files are **never overwritten** on upgrade; only missing new templates are seeded automatically. Delete a file from `config/` and restart to reset it to defaults.
## Configuration Reference (3-Tier Hierarchy)

Precedence order (highest wins): **1. `.env` Environment Variables** $\rightarrow$ **2. `config/<module>.json`** (hot-reloaded without container rebuild) $\rightarrow$ **3. Built-in Rust Defaults**.

| File (`config/*.json`) | Env Prefix | Key Configurable Parameters |
| :--- | :--- | :--- |
| **Core (`.env`)** | — | `ADMIN_USER`, `ADMIN_PASSWORD`, `PORT` (`8077`), `TZ` (`Asia/Kolkata`), `OVERWRITE_STATIC`, `RUST_LOG`, `CASPARSER_BIN` |
| **`auth.json`** | `AUTH_*` | `session_ttl_hours` (`12`), `min_password_length` (`8`), `max_user_id_length` (`64`), `max_display_name_length` (`100`), `max_email_length` (`120`), `allowed_user_id_symbols` (`"@._-"`), `session_cookie_name` (`"mf_session"`), `max_share_search_results` (`10`) |
| **`nav_sync.json`** | `NAV_*` | `rolling_window_days` (`85`), `default_seed_date` (`"2006-04-01"`), `morning_ist_hour` (`10`), `morning_ist_minute` (`30`), `night_ist_hour` (`23`), `night_ist_minute` (`45`), `stale_days_threshold` (`5`), `lifecycle_closed_days` (`100`), `min_rows_for_lifecycle_update` (`10000`), `http_timeout_secs` (`90`), `max_retries` (`4`), `retry_backoff_base_secs` (`5`), `chunk_delay_ms` (`500`), `scheme_types` (`[1, 2, 3]`), `readonly_cache_kb` (`16000`), `rw_cache_kb` (`32000`), `sse_keepalive_secs` (`25`) |
| **`portfolio.json`** | `PORTFOLIO_*` | `default_sec_112a_limit` (`125000.0`), `equity_ltcg_months` (`12`), `debt_cutoff_date` (`"2023-04-01"`), `ltcg_reform_date` (`"2024-07-23"`), `legacy_ltcg_months` (`36`), `post_reform_ltcg_months` (`24`), `reversal_match_window_days` (`15`), `reversal_keywords`, `active_units_epsilon` (`0.0001`), `default_tx_days` (`30`), `xirr_max_iters` (`35`), `xirr_initial_guesses`, `xlsx_sheet_name` (`"Portfolio Ledger"`) |
| **`cas_ingest.json`** | `CAS_*` | `max_upload_mb` (`25`), `casparser_bin` (`"/opt/casparser/bin/casparser"`), `history_limit` (`25`), `reconciliation_tolerance` (`0.001`), `equity_keywords`, `debt_keywords`, `hybrid_keywords`, `date_formats` |
| **`admin_ops.json`** | `ADMIN_*` | `max_sql_rows` (`500`), `default_log_filter` (`"mf_tracker=trace,tower_http=debug"`) |
| **`cams_automation.json`** | `CAMS_*` | `enabled` (`false`), `imap_host` (`"https://gmail.com"`), `imap_port` (`993`), `imap_mailbox` (`"INBOX"`), `sender_filter` (`"donotreply@camsonline.com"`), `unseen_only` (`true`), `default_attachment_name` (`"cams_cas.pdf"`), `subject_filter`, `dry_run_no_mark_seen` (`false`), `poll_interval_secs` (`900`) |
## Developer Architecture Guide

MF Tracker is organized as a **vertically sliced modular monolith** with strict domain isolation:

```text
mf_tracker/
├── config/             # Runtime JSON configs per domain module (auto-seeded by entrypoint.sh)
├── migrations/         # Embedded SQLite & SQLCipher DDL (001_schema, 002_auth, 003_portfolio)
├── src/
│   ├── main.rs         # Server boot, tracing reloader, DB unlock & background workers
│   ├── lib.rs          # Top-level module manifest & Axum router composer
│   ├── config.rs       # Core env loader & AppConfig::loopback_url helper
│   ├── config_loader.rs# Generic 3-tier JSON configuration loader
│   ├── state.rs        # Shared kernel (AppState, session store, VaultProvider trait)
│   ├── utils.rs        # Pure stateless helpers (canonical SHA-256 tx fingerprint, reversal check)
│   ├── auth/           # Black-box identity, Argon2id/SQLCipher crypto, Axum guards, users & sharing
│   ├── nav_sync/       # AMFI NAV HTTP fetcher, semicolon parser, 100d lifecycle & IST scheduler
│   ├── portfolio/      # FIFO engine, Indian tax rules, rolling XIRR, ledger CRUD & XLSX export
│   ├── cas_ingest/     # casparser subprocess adapter, identity mismatch guard & deduplication
│   ├── admin_ops/      # Admin SQL console, WAL checkpoint & hot-reload RUST_LOG switcher
│   └── cams_automation/# Autonomous IMAP poller forwarding CAS PDFs via loopback HTTP
└── static/           # Zero-build frontend (index.html, lazy partials/, modular ES js/)
```

1. **Zero Cross-Domain Coupling:** Domain slices never import another domain's internal repositories or services; they interact solely via `state.rs` traits (`VaultProvider`) or loopback HTTP calls.
2. **Pure Manifest `mod.rs` Files:** Every `mod.rs` contains only `pub mod` and `pub use` declarations; routes live in dedicated `routes.rs` files.


### Internal Module Subdirectory Conventions

Every domain slice (`src/<domain>/`) follows a consistent internal layout:
- **`mod.rs` / `config.rs` / `routes.rs`**: Pure module manifest, 3-tier settings struct, and Axum route table.
- **Vertical Sub-Concerns** (for multi-feature domains like `auth/users/`, `auth/sharing/`, `portfolio/ledger/`, `portfolio/analytics/`, `portfolio/export/`): Groups related features together before splitting into technical layers.
- **Technical Layer Folders**:
  - `api/` — Thin Axum HTTP handlers, request/response DTOs, and auth guards.
  - `services/` — Pure business logic, FIFO/tax/XIRR engines, parsers, and background workers.
  - `repository/` — SQLite & SQLCipher queries and atomic write transactions.
  - `models/` — Shared domain data structures and enums.
