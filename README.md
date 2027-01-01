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
   curl -fssL https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/Dockerfile -o Dockerfile
   curl -fssL https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/docker-compose.yml -o docker-compose.yml
   curl -fssL https://githubusercontent.com/NavjotSinghVirk16/mf_tracker/main/sample.env -o .env
   ```
2. **Edit `.env`** and set a strong `ADMIN_USER` and `ADMIN_PASSWORD` (encrypts `auth.db`), then build and start:
   ```bash
   docker compose build --no-cache && docker compose up -d
   ```
3. **Open `http://<your-server-ip>:8077`**, register your first account (auto-promoted to **Administrator**), and upload your CAS PDF.

## Updating to a Newer Release

```bash
docker compose build --no-cache && docker compose up -d
```
- **UI (`static`):** Auto-updates when `OVERWRITE_STATIC=true` in `.env` (set `false` to preserve custom UI edits).
- **Configs (`config/*.json`):** Preserved across upgrades by default (`OVERWRITE_CONFIG=false`, only seeding missing templates); set `OVERWRITE_CONFIG=true` in `.env` to overwrite `config/*.json` when a new release updates default templates.
## Configuration Reference (3-Tier Hierarchy)

Precedence order (highest wins): **1. `.env` Environment Variables** $\rightarrow$ **2. `config/<module>.json`** (hot-reloaded without container rebuild) $\rightarrow$ **3. Built-in Rust Defaults (`src/<module>/config.rs`)**.

> **Note for Self-Hosters & Developers:** `config/*.json` files are **not** stored in Git—they are generated and upgraded automatically on first boot directly from each module's `src/<module>/config.rs` schema. To inspect the generated JSON schemas locally before deploying, run `cargo run` (or `cargo check` / `cargo test`) in a local checkout and check `./config/*.json`.

| File (`config/*.json`) | Env Prefix | Key Configurable Parameters |
| :--- | :--- | :--- |
| **Core (`.env`)** | — | `ADMIN_USER`, `ADMIN_PASSWORD`, `PORT` (`8077`), `TZ` (`Asia/Kolkata`), `OVERWRITE_STATIC`, `RUST_LOG`, `CASPARSER_BIN` |
| **`auth.json`** | `AUTH_*` | `allow_registration` (`true`, hot-toggleable in Admin UI), `session_ttl_hours` (`12`), `min_password_length` (`8`), `max_user_id_length` (`64`), `max_display_name_length` (`100`), `max_email_length` (`120`), `allowed_user_id_symbols` (`"@._-"`), `session_cookie_name` (`"mf_session"`), `max_share_search_results` (`10`) |
| **`nav_sync.json`** | `NAV_*` | `rolling_window_days` (`85`), `default_seed_date` (`"2006-04-01"`), `morning_ist_hour` (`10`), `morning_ist_minute` (`30`), `night_ist_hour` (`23`), `night_ist_minute` (`45`), `stale_days_threshold` (`5`), `lifecycle_closed_days` (`100`), `min_rows_for_lifecycle_update` (`10000`), `http_timeout_secs` (`90`), `max_retries` (`4`), `retry_backoff_base_secs` (`5`), `chunk_delay_ms` (`500`), `scheme_types` (`[1, 2, 3]`), `readonly_cache_kb` (`16000`), `rw_cache_kb` (`32000`), `sse_keepalive_secs` (`25`) |
| **`portfolio.json`** | `PORTFOLIO_*` | `default_sec_112a_limit` (`125000.0`), `equity_ltcg_months` (`12`), `debt_cutoff_date` (`"2023-04-01"`), `ltcg_reform_date` (`"2024-07-23"`), `legacy_ltcg_months` (`36`), `post_reform_ltcg_months` (`24`), `reversal_match_window_days` (`15`), `reversal_keywords`, `active_units_epsilon` (`0.0001`), `default_tx_days` (`30`), `xirr_max_iters` (`35`), `xirr_initial_guesses`, `xlsx_sheet_name` (`"Portfolio Ledger"`) |
| **`cas_ingest.json`** | `CAS_*` | `max_upload_mb` (`25`), `casparser_bin` (`"/opt/casparser/bin/casparser"`), `history_limit` (`25`), `reconciliation_tolerance` (`0.001`), `equity_keywords`, `debt_keywords`, `hybrid_keywords`, `date_formats` |
| **`admin_ops.json`** | `ADMIN_*` | `max_sql_rows` (`500`), `default_log_filter` (`"mf_tracker=trace,tower_http=debug"`) |
| **`browser_auto.json`** | `BROWSER_*` | `enabled` (`true`, hot-toggleable in Admin UI), `dry_run` (`false`), `mode` (`"none"` \| `"container"` \| `"host"` \| `"bundled"`), `cdp_url`, `chromium_bin` (`"/usr/bin/chromium-headless-shell"`), `chromium_args`, `window_width` (`1280`), `window_height` (`900`), `cdp_connect_timeout_secs` (`6`), `page_timeout_secs` (`30`), `page_render_wait_secs` (`3`), `post_submit_wait_secs` (`4`), `lookback_days` (`365`), `request_ist_hour` (`8`), `request_ist_minute` (`0`), `poll_interval_secs` (`900`), `post_request_sync_delay_secs` (`300`), `cams_portal_url`, portal labels & CSS selectors |
| **`cams_automation.json`** | `CAMS_*` | `enabled` (`true`, hot-toggleable in Admin UI), `imap_host` (`"imap.gmail.com"`), `imap_port` (`993`), `imap_mailbox` (`"INBOX"`), `sender_filter` (`"donotreply@camsonline.com"`), `unseen_only` (`true`), `default_attachment_name` (`"cams_cas.pdf"`), `subject_filter`, `dry_run_no_mark_seen` (`false`), `poll_interval_secs` (`900`) |

## Environment Variables Reference (`.env`)

Every variable below can be set in `.env` (highest priority, overriding `config/<module>.json` and built-in Rust defaults):

| Variable | Allowed Values & Format | Default | What It Controls |
| :--- | :--- | :--- | :--- |
| `ADMIN_USER` | Non-empty string (`a-z0-9@._-`) | `admin` | Master administrator ID used to derive the SQLCipher key for `auth.db`. |
| `ADMIN_PASSWORD` | Strong string (min 8 chars) | *(Required)* | Master password used to encrypt and unlock `auth.db` at startup. |
| `PORT` / `HOST_PORT` | TCP port (`1`–`65535`) | `8077` | Internal HTTP bind port (`PORT`) and Docker host-mapped port (`HOST_PORT`). |
| `HOST_BIND_IP` | IPv4/IPv6 address (`0.0.0.0`, `127.0.0.1`) | `0.0.0.0` | Host network interface Docker binds to. |
| `TZ` | IANA timezone (`Asia/Kolkata`, `UTC`) | `Asia/Kolkata` | Controls IST sync schedules (`10:30 AM` / `11:45 PM IST`) and log timestamps. |
| `DATA_DIR` / `HOST_DATA_DIR` | Directory path | `./data` -> `/data` | Persistent storage for `amfi_nav.db`, `auth.db`, `cams_automation.db`, and `users/`. |
| `CONFIG_DIR` / `HOST_CONFIG_DIR` | Directory path | `./config` -> `/app/config` | Directory holding hot-reloadable module JSON configs (`*.json`). |
| `STATIC_DIR` / `HOST_STATIC_DIR` | Directory path | `./static` -> `/app/static` | Directory serving the Web UI (`index.html`, `js/`, `partials/`). |
| `OVERWRITE_STATIC` | `true` \| `false` | `true` | `true` updates `STATIC_DIR` on new image releases; `false` preserves local UI edits. |
| `OVERWRITE_CONFIG` | `true` \| `false` | `false` | `true` updates `CONFIG_DIR` JSON templates on new image releases; `false` preserves existing config files. |
| `RUST_LOG` | `trace` \| `debug` \| `info` \| `warn` \| `error` \| `off` (or `target=level`) | `mf_tracker=trace,tower_http=debug` | Initial backend log verbosity (also hot-reloadable in **Settings → DB Maintenance**). |
| `AUTH_ALLOW_REGISTRATION` | `true` \| `false` | `true` | Allows new user signups after the first admin account (locks the Admin UI toggle when set in `.env`). |
| `AUTH_SESSION_TTL_HOURS` | Positive integer (`>= 1`) | `12` | Sliding session inactivity timeout in hours before locking an unlocked vault. |
| `AUTH_MIN_PASSWORD_LEN` | Positive integer (`>= 1`) | `8` | Minimum character length enforced for user registration and password resets. |
| `AUTH_MAX_SHARE_SEARCH` | Positive integer (`>= 1`) | `10` | Max user autocomplete results returned when sharing or requesting a vault. |
| `AUTH_COOKIE_NAME` | Valid HTTP cookie token | `mf_session` | Name of the `HttpOnly; SameSite=Strict` session cookie. |
| `NAV_ROLLING_WINDOW_DAYS` | Positive integer (`1`–`90`) | `85` | Rolling window (days) swept on every automatic AMFI NAV sync run. |
| `NAV_DEFAULT_SEED_DATE` | ISO date (`YYYY-MM-DD`) | `2006-04-01` | Historical start date used when `amfi_nav.db` is completely empty. |
| `NAV_MIN_LIFECYCLE_ROWS` | Positive integer | `10000` | Minimum parsed NAV rows required before running 100-day scheme closure checks. |
| `NAV_STALE_DAYS` | Positive integer (`>= 1`) | `5` | Days without a fresh NAV before a held scheme triggers a staleness alert. |
| `NAV_CLOSED_DAYS` | Positive integer (`>= 1`) | `100` | Days without a NAV before marking a scheme `closed` (auto-reactivates on new NAV). |
| `NAV_HTTP_TIMEOUT_SECS` | Positive integer (`>= 1`) | `90` | HTTP request timeout in seconds for AMFI portal downloads. |
| `NAV_MAX_RETRIES` | Positive integer (`>= 1`) | `4` | Maximum retry attempts per AMFI chunk on network/HTML truncation errors. |
| `NAV_RETRY_BACKOFF_SECS` | Positive integer (`>= 1`) | `5` | Exponential retry base delay (`base * 2^(attempt-1)` seconds). |
| `NAV_CHUNK_DELAY_MS` | Non-negative integer (`ms`) | `500` | Polite delay in milliseconds between AMFI scheme-type requests. |
| `NAV_SSE_KEEPALIVE_SECS` | Positive integer (`>= 5`) | `25` | Heartbeat interval in seconds for `/api/events` live UI updates. |

| Variable | Allowed Values & Format | Default | What It Controls |
| :--- | :--- | :--- | :--- |
| `PORTFOLIO_SEC_112A_LIMIT` | Positive float (INR) | `125000.0` | Annual Indian Equity LTCG tax-free exemption limit (₹1,25,000 default). |
| `PORTFOLIO_EQUITY_LTCG_MONTHS` | Positive integer (months) | `12` | Holding period required for Equity funds to qualify as LTCG (`Sec 112A`). |
| `PORTFOLIO_REVERSAL_DAYS` | Positive integer (days) | `15` | Day window for pairing negative bounce/reversal entries with original buys. |
| `PORTFOLIO_ACTIVE_EPSILON` | Small positive float | `0.0001` | Minimum remaining units required to classify a holding as `Active` vs `Exited`. |
| `PORTFOLIO_DEFAULT_TX_DAYS` | Positive integer (`0` = all) | `30` | API fallback lookback in days when `days`/`from` query params are omitted (UI defaults to `MTD`). |
| `PORTFOLIO_XIRR_MAX_ITERS` | Positive integer (`>= 10`) | `35` | Maximum Newton-Raphson solver iterations per point when computing XIRR. |
| `PORTFOLIO_XLSX_SHEET` | Excel sheet title (`<= 31` chars) | `Portfolio Ledger` | Worksheet tab name inside exported `.xlsx` portfolio workbooks. |
| `PORTFOLIO_REVERSAL_KEYWORDS` | Comma-separated lowercase phrases | `reversal,reversed,bounced,...` | Phrases in transaction descriptions treated as non-taxable payment reversals. |
| `CASPARSER_BIN` | Executable path or command | `/opt/casparser/bin/casparser` | Path to the Python `casparser` CLI binary used to decrypt and parse CAS PDFs. |
| `CAS_MAX_UPLOAD_MB` | Positive integer (MiB) | `25` | Maximum allowed multipart upload size for CAS PDFs on `/api/cas/upload`. |
| `CAS_HISTORY_LIMIT` | Positive integer (`>= 1`) | `25` | Number of past CAS imports displayed in the Import History list. |
| `CAS_RECONCILE_TOLERANCE` | Non-negative float (units) | `0.001` | Unit variance threshold before flagging a CAS closing-balance mismatch warning. |
| `ADMIN_MAX_SQL_ROWS` | Positive integer (`>= 1`) | `500` | Row cap for `SELECT` queries executed in the Admin Manual SQL Console. |
| `CAMS_AUTO_ENABLED` | `true` \| `false` | `true` | Enables background IMAP polling and the user Auto-Sync drawer (locks the Admin UI toggle when set in `.env`). |
| `CAMS_IMAP_SENDER` | Email address (`""` = any) | `donotreply@camsonline.com` | `FROM` filter applied during IMAP `UID SEARCH`. |
| `CAMS_MAX_EMAILS` | Positive integer (`>= 1`) | `1` | Default cap for newest matching emails fetched per sync run (also configurable per user in UI). |
| `CAMS_IMAP_DRY_RUN` | `true` \| `false` | `false` | `true` processes attachments without marking matched emails as `\Seen`. |
| `CAMS_IMAP_TIMEOUT_SECS` | Positive integer (seconds) | `25` | TCP, TLS, and login timeout in seconds for IMAP mailback connections. |
| `CAMS_POLL_INTERVAL_SECS` | Positive integer (seconds) | `900` | Sleep interval between background IMAP polling sweeps (`900` = 15 minutes). |
| `CAMS_DEFAULT_ATTACHMENT` | Filename (`*.pdf`) | `cams_cas.pdf` | Fallback filename if an email's PDF MIME part omits `filename=`. |
| `INSTALL_CHROMIUM` | `true` \| `false` | `false` | Docker build arg: installs `chromium-headless-shell` inside the image only when `true` (for `BROWSER_MODE=bundled`). |
| `BROWSER_AUTO_ENABLED` | `true` \| `false` | `true` | Server-wide enable flag for automated browser CAS requests (locks Admin UI toggle when set in `.env`). |
| `BROWSER_DRY_RUN` | `true` \| `false` | `false` | `true` fills the portal form and saves `cams_dry_run.png` in `DATA_DIR` without clicking Submit. |
| `BROWSER_MODE` | `none` \| `container` \| `host` \| `bundled` | `none` | Selects browser automation mode (`none` hides the **Request New CAS** button in the UI). |
| `BROWSER_CDP_URL` | HTTP or WS endpoint (`host:port`) | Local Docker host port `9222` | Remote DevTools endpoint used when `BROWSER_MODE` is `container` or `host`. |
| `BROWSER_CHROMIUM_BIN` | Executable path | `/usr/bin/chromium-headless-shell` | Local headless Chromium binary path used when `BROWSER_MODE=bundled`. |
| `BROWSER_CDP_TIMEOUT_SECS` | Positive integer (seconds) | `6` | Connection timeout when discovering the remote browser's WebSocket endpoint. |
| `BROWSER_PAGE_TIMEOUT_SECS` | Positive integer (seconds) | `30` | Maximum page load timeout for automated browser sessions. |
| `BROWSER_RENDER_WAIT_SECS` | Positive integer (seconds) | `3` | Wait time after navigation for SPA form controls to render before filling fields. |
| `BROWSER_SUBMIT_WAIT_SECS` | Positive integer (seconds) | `4` | Post-submit wait time to read confirmation or reCAPTCHA feedback from the portal. |
| `BROWSER_CAS_LOOKBACK_DAYS` | Positive integer (days) | `365` | Rolling lookback window in days used for the **Specific Period** CAMS CAS request. |
| `BROWSER_REQUEST_IST_HOUR` | Integer (`0`–`23`) | `8` | Preferred IST hour (`Asia/Kolkata`) for subsequent scheduled CAS requests (1st run fires immediately). |
| `BROWSER_REQUEST_IST_MINUTE` | Integer (`0`–`59`) | `0` | Preferred IST minute (`Asia/Kolkata`) for subsequent scheduled CAS requests. |
| `BROWSER_POLL_INTERVAL_SECS` | Positive integer (seconds) | `900` | Background scheduler check interval in seconds (`900` = 15 minutes). |
| `BROWSER_POST_REQUEST_DELAY_SECS` | Positive integer (seconds) | `300` | Delay in seconds before triggering loopback `/api/cams-auto/imap-sync` after a CAS submission (`300` = 5 minutes). |
| `BROWSER_CAMS_PORTAL_URL` | Portal URL | CAMS CAS portal path | Target CAMS Consolidated Account Statement portal URL. |


## Developer Architecture Guide

MF Tracker is organized as a **vertically sliced modular monolith** with strict domain isolation:

```text
mf_tracker/
├── config/             # Runtime JSON configs per domain module (auto-seeded by entrypoint.sh)
├── migrations/         # Embedded SQLite & SQLCipher DDL (001_schema, 002_auth, 003_portfolio)
├── src/
│   ├── main.rs         # Server boot, tracing reloader, DB unlock & background workers
│   ├── lib.rs          # Top-level module manifest & Axum router composer
│   ├── config.rs       # Core env loader (DATA_DIR, STATIC_DIR, PORT, ADMIN_USER, ADMIN_PASSWORD)
│   ├── config_loader.rs# Generic 3-tier JSON configuration loader
│   ├── state.rs        # Hub-and-Spoke kernel (AppState, sessions, auth guard re-exports, 7 provider traits)
│   ├── utils.rs        # Pure stateless helpers (canonical SHA-256 tx fingerprint, reversal check)
│   ├── auth/           # Black-box identity (SqliteIdentityProvider), Argon2id/SQLCipher, guards, users & sharing
│   ├── nav_sync/       # AMFI NAV fetcher, parser, SqliteNavProvider, schema/audit/repo & IST scheduler
│   ├── portfolio/      # FIFO engine, Indian tax rules, XIRR, ledger CRUD, ledger_grid & XLSX export
│   ├── cas_ingest/     # casparser CLI runner, serde helpers, adapter, mismatch guard & deduplication
│   ├── admin_ops/      # Admin SQL console, WAL checkpoint & hot-reload RUST_LOG switcher
│   ├── cams_automation/# Autonomous IMAP poller importing CAS PDFs via CasIngestProvider
│   └── browser_auto/   # Pure-Rust CDP browser automation (none/container/host/bundled modes)
└── static/           # Zero-build frontend (index.html, lazy partials/, black-box js/{core,auth,overview,chart,tax,ledger,import,admin}/)
```

1. **Strict Black-Box Boundaries:** Internal layers (`api/`, `repository/`, `services/`, `models/`, `parsers/`, `guards/`, `vault/`) are private (`mod`) to each domain slice. Domains never import sibling domains or query another domain's SQLite database directly; they interact solely via `state.rs` dependency-inversion traits (`VaultProvider`, `NavProvider`, `IdentityProvider`, `CasIngestProvider`, `PortfolioMaintenanceProvider`, `CamsAutomationProvider`) wired in `main.rs`.
2. **Pure Manifest `mod.rs` Files:** Every `mod.rs` contains only module declarations and narrow `pub use` facades; routes live in dedicated `routes.rs` files.

### Hub-and-Spoke Information Flow

```text
                        +---------------------------+

                        |        src/main.rs        |
                        |     (Composition Root)    |
                        |  Wires all 6 providers &  |
                        |  spawns background tasks  |
                        +-------------+-------------+
                                      |
                                      v
+-------------------+   +---------------------------+   +-------------------+

|       auth/       |-->|     HUB: src/state.rs     |<--|     nav_sync/     |
| - SqliteIdentity  |   |         (AppState)        |   | - SqliteNavProv   |
| - Guards & Shares |   |                           |   | - AMFI Scheduler  |
+-------------------+   | Re-exported Auth Guards:  |   +-------------------+

                        |  * AuthenticatedUser      |
+-------------------+   |  * PortfolioViewer        |   +-------------------+

|    portfolio/     |-->|  * OwnerWriteGuard        |<--|    cas_ingest/    |
| - SqlCipherVault  |   |  * AdminUser, ShareScopes |   | - DirectCasIngest |
| - DirectPortfolio |   |                           |   |   (PDF -> Vault)  |
|   Maint (relink)  |   | 6 Provider Traits:        |   +-------------------+
+-------------------+   |  1. IdentityProvider      |

                        |  2. NavProvider           |   +-------------------+
+-------------------+   |  3. VaultProvider         |<--|  cams_automation/ |

|    admin_ops/     |-->|  4. CasIngestProvider     |   | - DirectCamsAuto  |
| - SQL Console     |   |  5. PortfolioMaintProvider|   | - IMAP Poller     |
| - WAL / RUST_LOG  |   |  6. CamsAutomationProvider|   +-------------------+
+-------------------+   +-------------+-------------+
                                      ^
                                      |
                        +-------------+-------------+

                        |       browser_auto/       |
                        |  - CDP Portal Submitter   |
                        |  - Scheduled CAS Runner   |
                        +---------------------------+
```

````mermaid
flowchart TB
    classDef hub fill:#172554,stroke:#60a5fa,stroke-width:2.5px,color:#eff6ff
    classDef core fill:#1e1b4b,stroke:#818cf8,stroke-width:1.5px,color:#e0e7ff
    classDef domain fill:#0f172a,stroke:#38bdf8,stroke-width:1.5px,color:#f1f5f9
    classDef sub fill:#1e293b,stroke:#475569,stroke-width:1px,color:#cbd5e1
    classDef db fill:#064e3b,stroke:#10b981,stroke-width:1.5px,color:#ecfdf5

    %% Top Ring: Boot & Core Domains
    Main["<b>src/main.rs</b><br/>Composition Root"]:::core
    Auth["<b>auth/</b><br/>IdentityProvider"]:::domain
    Nav["<b>nav_sync/</b><br/>NavProvider"]:::domain
    Admin["<b>admin_ops/</b><br/>SQL & RUST_LOG"]:::domain

    %% Sub-boxes & DBs (Top Row — sits cleanly above domains)
    AuthDb[("auth.db (SQLCipher)")]:::db
    AuthSub["Guards • Users • Sharing"]:::sub
    NavSub["AMFI Fetcher • 100d Lifecycle • SSE"]:::sub
    NavDb[("amfi_nav.db (WAL)")]:::db

    AuthDb --- Auth
    AuthSub --- Auth
    NavSub --- Nav
    NavDb --- Nav

    %% Top Spokes -> Central Hub
    Main -->|wires 6 traits| Hub
    Auth <-->|guards & shares| Hub
    Nav <-->|NAVs & events| Hub
    Admin <-->|AdminUser| Hub

    %% Center Hub
    Hub(("<b>HUB: src/state.rs</b><br/>AppState • Sessions • 6 Traits")):::hub

    %% Central Hub -> Bottom Spokes
    Hub <-->|Vault & Maint| Port
    Hub <-->|CasIngest| Cas
    Hub <-->|CamsAuto| Cams
    Hub <-->|creds & sync| Browser

    %% Bottom Ring: Portfolio & Automation Domains
    Port["<b>portfolio/</b><br/>Vault & Maint"]:::domain
    Cas["<b>cas_ingest/</b><br/>CasIngestProvider"]:::domain
    Cams["<b>cams_automation/</b><br/>CamsAutoProvider"]:::domain
    Browser["<b>browser_auto/</b><br/>CDP Scheduler"]:::domain

        %% Sub-boxes (Bottom)
    PortSub["FIFO • Sec 112A Tax • XIRR • XLSX"]:::sub
    CasSub["casparser CLI • SHA-256 Dedup"]:::sub
    PortDb[("portfolio_<id>.db (SQLCipher)")]:::db
    CamsDb[("cams_automation.db")]:::db
    BrowserDb[("browser_auto.db")]:::db

    Port --- PortSub
    Port --- PortDb
    Cas --- CasSub
    Cams --- CamsDb
    Browser --- BrowserDb

````

### Internal Module Subdirectory Conventions

Every domain slice (`src/<domain>/`) follows a consistent internal layout:
- **`mod.rs` / `config.rs` / `routes.rs`**: Pure module manifest, 3-tier settings struct, and Axum route table.
- **Vertical Sub-Concerns** (for multi-feature domains like `auth/users/`, `auth/sharing/`, `portfolio/ledger/`, `portfolio/analytics/`, `portfolio/export/`): Groups related features together before splitting into technical layers.
- **Technical Layer Folders**:
  - `api/` — Thin Axum HTTP handlers, request/response DTOs, and auth guards.
  - `services/` — Pure business logic, FIFO/tax/XIRR engines, parsers, and background workers.
  - `repository/` — SQLite & SQLCipher queries and atomic write transactions.
  - `models/` — Shared domain data structures and enums.
