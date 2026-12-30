# `mf_tracker` Engineering & Refactoring Ruleset

1. **Vertical Domain Slices (Modular Monolith):**
   - Organize `src/` into 7 independent top-level domain slices (`auth`, `nav_sync`, `portfolio`, `cas_ingest`, `admin_ops`, `cams_automation`, `browser_auto`).
   - Group related code vertically into subdirectories by sub-concern (e.g., `auth/guards/`, `auth/users/`, `auth/sharing/`, `portfolio/ledger/`, `portfolio/analytics/`, `portfolio/export/`), with `api/`, `repository/`, and `services/` nested inside each sub-concern.

2. **Zero Cross-Domain Coupling & Strict 1-to-1 DB Ownership:**
   - Domain modules must **never** import another domain's internal `repository`, `services`, or `models` (zero sideways `crate::<sibling>` imports) and must **never** use internal loopback HTTP calls.
   - Each SQLite/SQLCipher database has a **single owning domain module** (`amfi_nav.db` -> `nav_sync`, `auth.db` -> `auth`, `portfolio_<id>.db` -> `portfolio`, `cams_automation.db` -> `cams_automation`, `browser_auto.db` -> `browser_auto`). No other module may run SQL queries against another domain's database.
   - Modules interact **only** via Dependency Inversion Traits defined in the thin central Hub (`src/state.rs`: `IdentityProvider`, `NavProvider`, `VaultProvider`, `CasIngestProvider`, `PortfolioLedgerProvider`, `PortfolioMaintenanceProvider`, `CamsAutomationProvider`), wired once at startup in `src/main.rs`.

3. **Pure Manifest `mod.rs` Files:**
   - Every `mod.rs` must contain **only** `mod ...;` / `pub mod ...;` and `pub use ...;` declarations—zero business logic, structs, or route definitions.
   - Route definitions live in dedicated `routes.rs` files.

4. **Single-Responsibility Files:**
   - Each `.rs` file handles **one** distinct job (e.g., separating `users.rs`, `credentials.rs`, and `admin_users.rs`; separating `extractors.rs` from `shared_viewer.rs`).

5. **3-Tier Externalized Configuration (`Built-in Default` -> `config/<module>.json` -> `.env`):**
   - Never hardcode operational constants inside module logic.
   - Each domain module defines a `#[derive(Deserialize, Default)]` config struct (with `#[serde(default)]`) loaded via `crate::config_loader::load_module_config("<module>")` from `<CONFIG_DIR>/<module>.json` (`CONFIG_DIR` defaults to `./config`, mounted read-only at `/app/config` in Docker), with `.env` environment variables overriding JSON values.
6. **Strict Code Delivery, Explanation & Testing Rules:**
   - **Plain Language & Codebase Grounding:** Explain technical and Rust concepts in simple, everyday language grounded in `mf_tracker` examples.
   - **Zero Guesswork & `.txt` Output:** Always reference the latest codebase snapshot provided in context and format updated/proposed code in `.txt` blocks.
   - **Find-and-Replace Blocks Only (<= 40 Lines):** Deliver edits as surgical `FIND` / `REPLACE` blocks. Every code block (`FIND`, `REPLACE`, or new file chunk) must **strictly not exceed 40 lines**. Split larger files into sequential <= 40-line blocks, this limit applies to new files as well.
   - **Single-Go Terminal Commands:** Use single-line `mkdir -p` / `touch` / `mv` / `cat << 'EOF'` commands when creating directory trees and `mod.rs` manifests.
   - **URL Auto-Link Prevention & HTML Artifact Safety:** Avoid bare `https://` or `imap.` strings in Rust/shell code (`concat!(...)` in Rust). When providing code containing URLs/paths or Rust generics that risk HTML corruption, replace `/` with `||||` and generic angle brackets `<` / `>` with `[[[[` / `]]]]` (leaving normal `<`, `>`, `<=`, `>=` comparison operators unchanged), and state after each `REPLACE` block whether any substitutions were made.
      - **Targeted Substitution Only (`<` / `>` and `/`):** Avoid bare `https://` or `imap.` strings in Rust/shell code (`concat!(...)` in Rust). Do not apply blanket replacements—only substitute `<` / `>` with `[[[[` / `]]]]` on angle-bracketed tokens that risk being parsed or stripped as HTML tags (e.g., Rust type generics like `Vec<String>`, `Result<(), String>`, or literal HTML tags), leaving comparison operators (`<`, `>`, `<=`, `>=`) and arrows (`->`, `=>`) unchanged. Only substitute `/` with `||||` inside web URLs (`http://...`, `https://...`) that risk auto-linking or URL truncation, leaving filesystem paths, division operators, comments (`//`), and closing tags untouched. State clearly after each `REPLACE` block whether any substitutions were made.
      - **Avoid including risky artifacts in find block:** Break the find block to avoid putting >, < or http urls in the find block, split the find / replace block to work around these.

   - **Logical Feature-Grouped Git Commits:** Group all closely related file changes that belong to the same feature, refactor, or bug fix into **one single commit** at the end of that logical unit (never emit separate commits per file when the files serve one goal). Format multi-file commits with a concise summary heading followed bullet sub-points naming each changed file and what changed (`- path/to/file: plain-language change`). Only emit separate commits—placed immediately in between patches—when fixing **distinct, unrelated** issues in the same response. Always include this rule in Chunk 1 of session handoff prompts. An exception to this could be if a single related change is too large, in that case group the commits with sub changes.
   - **Preserve Business Logic & Critical Tests:** Be extra cautious when modifying financial/tax/FIFO/CAS logic. Automatically write unit/integration tests for new code, and never weaken or alter `CRITICAL_INVARIANT` business-logic tests without explicit discussion and approval first.
   - **Wait before giving me code:** When i ask you a question or give you a task where i not explicitly asking for code, just give me a plain answer without the code. I might have a follow up question or suggestion. Give me the code when i specifically ask for it.

7. **Incremental Verification & Runtime Target:**
   - Target runtime is **Debian Trixie (`debian:trixie-slim`)** with SQLCipher (`bundled-sqlcipher-vendored-openssl`) and `rustls`.
   - Keep every slice lean (zero unnecessary dependencies or runtime bloat) and verify each slice with `cargo test && node --test tests/*.test.mjs`, preserving 100% of existing features and API contracts.


8. **Release and Test Environment:**
   - All my releases and the docker related files in the repo are designed towards pulling the binary from github for implementation.
   - However, I also have a local test invironment where a modified version of docker related files (docker-compose.yml, Dockerfile & .env) are stored out of my repo in /home/navjot/docker-compose/mf_tracker. This setup do not use the docker related files of the repo, rather it simply copies the binary from target/release directory of my project and creates a container for my testing. Remeber to give instructions for updating these files as well whenever you touch the repo files.  

9. **No Hard Coded Magic Numbers of Strings:**
   - Do not include magic numbers and strings in the code - if you find any prompt me to change it.
   - If required, such numbers / strings to be put into config.json (follow the 3-Tier Externalized Configuration).
   - Such numbers and strings are acceptable for the code responsible for drawing the UI, but never for the bussiness logic.