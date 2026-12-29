# MF Tracker — Business Flow & Ladder Logic (v0.4.4-beta.1)

## 1. Hub-and-Spoke Architecture & Config Precedence
- SPA Frontend (static/) talks via JSON + SSE (/api/events) to Axum (src/main.rs).
- Central Kernel (src/state.rs) holds AppState and 7 dependency-inversion traits (strict 1-to-1 DB ownership).
- The 7 domain modules never import each other directly; they only call state.rs traits.
- Config Precedence Ladder (src/config_loader.rs, highest wins):
  1. .env Environment Variables (e.g., PORTFOLIO_SEC_112A_LIMIT, NAV_STALE_DAYS)
  2. config/<module>.json (hot-reloaded when file mtime changes)
  3. Built-in Rust Default structs in src/<module>/config.rs

## 2. Server Startup & Readiness Gate (src/main.rs & src/state.rs)
[Container Start]
  |-- Rung 1: Load AdminOpsConfig::default_log_filter -> start tracing logger
  |-- Rung 2: Load AppConfig::from_env() (DATA_DIR, STATIC_DIR, PORT, ADMIN_USER, ADMIN_PASSWORD)

  |-- Rung 3: Open amfi_nav.db in WAL mode & run migrations/001_schema.sql
  |-- Rung 4: Derive Argon2id key from ADMIN_USER:ADMIN_PASSWORD -> unlock auth.db
  |-- Rung 5: Check if nav_history already has rows:

  |     |-- YES (Normal Restart): startup_ready = true  --> UI opens immediately
  |     |-- NO  (Brand-New DB):     startup_ready = false --> UI holds on #startupHoldingOverlay
  |-- Rung 6: Wire all 7 Hub trait providers into AppState
  |-- Rung 7: Spawn 3 background workers (nav_sync, cams_automation, browser_auto)

  |-- Rung 8: Bind HTTP server on 0.0.0.0:PORT and serve /api/* + static SPA
## 3. Authentication, Vault Unlock & Security Guards (src/auth/)
- Register & Login Ladder:
  1. First user registered (users == 0) is auto-promoted to role = "admin".
  2. Subsequent signups check AuthModuleConfig.allow_registration.
  3. Password hashed with Argon2id; per-user SQLCipher key derived from user_id:password + salt.
  4. Unlocks users/portfolio_<id>.db and stores connection in AppState.sessions (64-hex token).
- Per-Request Guard Ladder:
  1. AuthenticatedUser: Validates Bearer token or HttpOnly session cookie (else 401).
  2. AdminUser: Verifies user.role == "admin" in auth.db (else 403).
  3. OwnerWriteGuard: Rejects writes/uploads with 403 when X-Portfolio-Owner != caller.
  4. PortfolioViewer: Opens owner vault with PRAGMA query_only = ON + checks tab ShareScopes.

## 4. AMFI NAV Sync & 100-Day Lifecycle (src/nav_sync/)
- Triggers: Startup boot, Scheduled IST (10:30 AM & 11:45 PM IST), or Manual Admin Backfill.
- Two-Phase Sync Ladder (protected by Semaphore(1) lock):
  1. Phase 1 (85-Day Rolling Sweep): Seeds from 2006-04-01 if empty, else sweeps last 85 days.
  2. Validation & Parse: Rejects HTML error pages or truncated lines; parses via ColumnMap.
  3. Conditional UPSERT: Writes to nav_history only when NAV differs by > 1e-6.
  4. 100-Day Lifecycle (when >= 10,000 rows parsed):
     - Closed scheme with NAV in last 100d -> status = "reactivated".
     - Active scheme with NAV in last 100d -> status = "active".
     - Scheme with zero NAVs in last 100d -> status = "closed".
  5. Phase 2 (Gap Backfill): Finds oldest MAX(nav_date) of active funds & fills any lag gap.
  6. Broadcasts SSE {"kind": "nav_updated", ...} to refresh connected browsers.
## 5. CAS PDF Ingestion & Deduplication (src/cas_ingest/)
[PDF Bytes + Optional Password]

  |-- Rung 1: Write PDF to TempCasWorkspace in /tmp (auto-deleted via Drop trait)
  |-- Rung 2: Run Python casparser CLI -> deserialize JSON via tolerant serde_helpers
  |-- Rung 3: Pair statutory charges on same date & scheme:
  |     |-- STAMP_DUTY_TAX -> parent.stamp_duty += fee; gross_amount = net + stamp_duty
  |     |-- STT_TAX        -> parent.stt += fee; net_amount = gross - stt
  |-- Rung 4: Drop non-financial rows (MISC, UNKNOWN, Zero Balance SIP / ZSIP)
  |-- Rung 5: Identity Mismatch Guard (compares Name, Email, PAN against vault; pauses for UI confirm)
  |-- Rung 6: Resolve ISIN against amfi_nav.db to attach scheme_code & category
  |-- Rung 7: Partial CAS Opening Balance: synthesizes OPENING_BALANCE on (statement_from - 1d)
  |-- Rung 8: Delegate to PortfolioLedgerProvider (src/portfolio/ — sole owner of portfolio_<id>.db):
  |     |-- Atomic SQLite tx: SHA-256 fingerprint -> INSERT OR IGNORE
  |     |-- Auto-purges synthetic OPENING_BALANCE once real prior history covers that balance
  |-- Broadcasts SSE {"kind": "cas_imported", ...}

## 6. Portfolio FIFO & Reversal Engine (src/portfolio/analytics/)
- SQLite loads transactions ordered by: tx_date ASC, Buys (units > 0) before Sells, id ASC.
- Per-(Folio, ISIN) Queue Ladder:
  1. Buy / SIP / Switch-In / OPENING_BALANCE (units > 0): Push FifoLot to back; XIRR outflow (-gross).
  2. Reversal / Bounced SIP (keyword match or matching negative entry within 15d):
     - Removes matching bounced lot from VecDeque and removes original outflow from XIRR.
  3. Redemption / Switch-Out (units < 0): Pops oldest FifoLots from front; gain = net - cost; XIRR inflow (+net).
  4. DIVIDEND (units == 0): Adds net_amount to realised_gain and XIRR inflow (+net).
## 7. Indian Capital Gains, Tax Harvesting & Rolling XIRR
- Indian FY: April 1 to March 31.
- Tax Classification Rules:
  - Equity: > 12 months = LTCG (Sec 112A); <= 12 months = STCG (Sec 111A).
  - Debt: Bought >= 2023-04-01 = Always STCG (Sec 50AA); older debt uses 24m (post Jul 23, 2024) or 36m.
  - Hybrid / Other: LTCG if held > 24 months (for sales >= 2024-07-23) or > 36 months prior.
- Tax-Harvesting Scanner (Default Rs 1,25,000 Sec 112A Limit):
  1. Headroom = max(0, Limit - Already Realised Equity LTCG in Current FY).
  2. Skips any fund with OPENING_BALANCE or unreconciled unit gap.
  3. Scans each active Equity FIFO queue from oldest lot; stops before any <= 12m STCG lot.
  4. Greedily allocates oldest profitable LTCG lots (full or partial) up to Headroom.
- Rolling XIRR & XLSX Export:
  - Builds weekday + tx/NAV date grid; carries forward last known NAV across holidays.
  - Warm-started Newton-Raphson solver computes rolling XIRR at every chart point & Excel row.

## 8. CAMS Automation & Live SSE UI Sync
- Browser Portal Automation (browser_auto/):
  - Triggered manually or on schedule (1st run immediate, then 08:00 IST every N days).
  - Connects via BROWSER_MODE (container / host / bundled), submits CAMS CAS form, schedules IMAP sync (+5m).
- IMAP Mailback Poller (cams_automation/):
  - Polls IMAP over TLS (port 993) every 15m or on demand; passes PDF bytes in memory to CasIngestProvider.
- Live SSE Stream (/api/events & static/js/live-sync.js):
  - Filters events per user & shared access; auto-refreshes active UI tabs + shows subtle toasts.

## 9. End-to-End Business Flow & Edge-Case Diagram (Mermaid)

```mermaid
flowchart TD
    Boot([Container Start]) --> Cfg["3-Tier Config: .env -> JSON -> Default"]
    Cfg --> DbInit[Open amfi_nav.db WAL & Unlock auth.db]
    DbInit --> HasNav{nav_history has rows?}
    HasNav -- Yes --> ReadyTrue[startup_ready = true: Instant UI]
    HasNav -- No  --> ReadyHold[startup_ready = false: Hold Overlay]

    Req([Incoming /api/* Request]) --> AuthG{AuthenticatedUser?}
    AuthG -- No --> E401[401 Unauthorized]
    AuthG -- Yes --> WriteG{"Write & Shared View?"}
    WriteG -- Yes --> E403W[403 Read-Only Guard]
    WriteG -- No --> ScopeG{Owner or Allowed Scope?}
    ScopeG -- No --> E403S[403 Forbidden]
    ScopeG -- Yes --> DomainExec[Execute Domain Handler]

    NavTrig([Startup / 10:30 & 23:45 IST / Manual]) --> NavLock{Acquire Semaphore 1}
    NavLock -- Busy --> NavSkip[409 Sync Already Running]
    NavLock -- OK --> Sweep85[Phase 1: 85d Sweep or 2006 Seed]
    Sweep85 --> ValidAmfi{Valid Text & Not Truncated?}
    ValidAmfi -- No --> Retry[Exponential Backoff Retry]
    ValidAmfi -- Yes --> UpsertNav[Conditional UPSERT diff > 1e-6]
    UpsertNav --> LifeGate{Parsed >= 10,000 rows?}
    LifeGate -- Yes --> Life100[100d Rule: active / closed / reactivated]
    LifeGate -- No  --> GapChk[Phase 2: Backfill Lagging Active Funds]
    Life100 --> GapChk
    GapChk --> SseNav[Broadcast SSE nav_updated]
```
```mermaid
flowchart TD
    CasIn([Manual PDF Upload or IMAP Fetch]) --> TempWs[TempCasWorkspace in /tmp + casparser CLI]
    TempWs --> PairTax[Pair STAMP_DUTY_TAX & STT_TAX; Drop ZSIP]
    PairTax --> IdChk{Name / Email / PAN Mismatch?}
    IdChk -- Unconfirmed --> MismatchModal[Return requires_confirmation = true]
    IdChk -- OK / Confirmed --> OpenBal{Partial CAS open_units > 0?}
    OpenBal -- Yes --> SynthOB[Synthesize OPENING_BALANCE on from - 1d]
    OpenBal -- No  --> TxCommit[PortfolioLedgerProvider: Atomic INSERT OR IGNORE]
    SynthOB --> TxCommit
    TxCommit --> AutoPurge[Auto-Purge OPENING_BALANCE if Prior History Covers]
    AutoPurge --> SseCas[Broadcast SSE cas_imported]

    FifoIn([Load Txns: date ASC, Buys Before Sells]) --> TxKind{Transaction Type}
    TxKind -- Buy / SIP / OB --> PushLot[Push FifoLot; XIRR Outflow -gross]
    TxKind -- Reversal / Bounce --> CancelLot[Remove Matched Lot & Outflow; 0 Gain]
    TxKind -- Sell / Switch-Out --> PopFifo[Pop Oldest FifoLots; Gain = Net - Cost]
    TxKind -- Dividend --> DivGain[Add Net to Realised Gain & XIRR +net]

    PopFifo --> TaxClass{Category & Holding Period}
    TaxClass -- Equity > 12m --> Ltcg112[Sec 112A LTCG]
    TaxClass -- Equity <= 12m --> Stcg111[Sec 111A STCG]
    TaxClass -- Debt >= Apr 2023 --> Stcg50[Sec 50AA Always STCG]
    TaxClass -- Legacy Debt / Hybrid --> ReformChk{> 24m post-Jul24 or > 36m?}
    ReformChk -- Yes --> LtcgOth[LTCG]
    ReformChk -- No  --> StcgOth[STCG]

    Harvest([Sec 112A Scanner: Rs 1.25L Limit]) --> SkipInc{Has OPENING_BALANCE or Unit Gap?}
    SkipInc -- Yes --> SkipFund[Skip Incomplete Fund]
    SkipInc -- No  --> StopStcg[Scan Oldest Lots; Stop Before <= 12m Lot]
    StopStcg --> AllocHeadroom[Allocate Oldest Profitable Lots up to Headroom]

    Portal([Browser Auto: Manual or 08:00 IST]) --> SubmitCas[Submit CAMS Form] --> Wait5m[Wait 5m + 3m Retry] --> ImapSync["TLS IMAP Poller -> CasIngestProvider"]
```
