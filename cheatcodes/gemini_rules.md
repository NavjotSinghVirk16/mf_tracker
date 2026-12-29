
# `mf_tracker` Engineering & Refactoring Ruleset

1. **Vertical Domain Slices (Modular Monolith):**
   - Organize `src/` into independent top-level domain slices (`auth`, `nav_sync`, `portfolio`, `cas_ingest`, `admin_ops`, `cams_automation`).
   - Group related code vertically into subdirectories by sub-concern (e.g., `auth/guards/`, `auth/users/`, `auth/sharing/`), with `api/`, `repository/`, and `services/` nested inside each sub-concern.

2. **Zero Cross-Domain Coupling (Black-Box Boundaries):**
   - Domain modules must **never** import another domain's internal `repository`, `services`, or `models`.
   - Modules interact **only** via:
     - **Loopback HTTP APIs** (e.g., `cams_automation` calling `/api/auth/me` and `/api/cas/upload`), OR
     - **Dependency Inversion Traits** defined in the thin top-level shared kernel (`src/state.rs`, such as `VaultProvider`), wired once at startup in `src/main.rs`.

3. **Pure Manifest `mod.rs` Files:**
   - Every `mod.rs` must contain **only** `pub mod ...;` and `pub use ...;` declarations—zero business logic, structs, or route definitions.
   - Route definitions live in dedicated `routes.rs` files.

4. **Single-Responsibility Files:**
   - Each `.rs` file handles **one** distinct job (e.g., separating `users.rs`, `credentials.rs`, and `admin_users.rs`; separating `extractors.rs` from `shared_viewer.rs`).

5. **3-Tier Externalized Configuration (`Built-in Default` -> `config/<module>.json` -> `.env`):**
   - Never hardcode operational constants inside module logic.
   - Each domain module defines a `#[derive(Deserialize, Default)]` config struct (with `#[serde(default)]`) loaded via `crate::config_loader::load_module_config("<module>")` from `<CONFIG_DIR>/<module>.json` (`CONFIG_DIR` defaults to `./config`, mounted read-only at `/app/config` in Docker), with `.env` environment variables overriding JSON values.

6. **Strict Code Delivery & Formatting Rules:**
   - **Zero Guesswork:** Always reference the latest codebase snapshot provided in context.
   - **Find-and-Replace Blocks Only:** Deliver edits as surgical `FIND` / `REPLACE WITH` blocks.
   - **40-Line Hard Limit:** Every code block (`FIND`, `REPLACE WITH`, or new file chunk) must **strictly not exceed 40 lines**. Split larger files into sequential <= 40-line blocks.
   - **Single-Go Terminal Commands:** Use single-line `mkdir -p` / `touch` / `mv` / `cat << 'EOF'` commands when creating directory trees and `mod.rs` manifests.
   - **URL Auto-Link Prevention:** Avoid bare `https://` or `imap.` strings in Rust code or shell commands that trigger markdown auto-linking (use `concat!(...)` in Rust or `||` placeholders in shell commands where needed).
   - **Handling html artifacts:** Whenever giving me any code that has urls, replace every / with |||| and if there are vector notations replace < with [[[[ and > with ]]]], use similar approch for any other stuff that has a risk of getting corrupted - do not overdo these substitutions for example it is not required when there is only one > or < used as a matematical operator - indicate after each replace block if any such substitutions were made in that specific block.
   - **Atomic Git Commits:** Always provide a copy-pasteable Git commit message (in a `.txt` block) immediately after every atomic change (group multiple related changes in a single atomic commit, ensuring reasonable number of changes). When fixing multiple issues or making multiple logical changes in a single response, place the individual Git commit message right after each atomic patch—in between changes—so each logical step can be committed cleanly on its own. Always include this rule in Chunk 1 of session handoff prompts.
   - **Preserve business logic:** Always be extra cautious when making changes to business logic related code.
   - **There are never enough tets:** Always automatically give new unit tests for any new code.
   - **Preserve bussiness logic reletad tests:** Do not make changes to business critical tests just to suit the code - any such changes to tests are to be based on an explicit discussion (where you justify why it is required and why it would preserve my business logic) and alignment with me.  


7. **Incremental Verification & Runtime Target:**
   - Target runtime is **Debian Trixie (`debian:trixie-slim`)** with SQLCipher (`bundled-sqlcipher-vendored-openssl`) and `rustls`.
   - Keep every slice lean (zero unnecessary dependencies or runtime bloat) and verify each slice with `cargo check` and `cargo test` before moving to the next, preserving 100% of existing features and API contracts.
