The very initial basic design by AI - not yet customised to my needs

mf_tracker_backend/
├── Cargo.toml                  # List of external libraries (crates) you use
├── Dockerfile                  # Instructions to package this into a Docker container
└── src/
    ├── main.rs                 # Starts the server and opens the SQLite files
    ├── state.rs                # Holds shared items (like DB connections) for all routes
    ├── error.rs                # Turns Rust errors into clean HTTP error messages
    │
    ├── models/                 # DATA SHAPES (No logic, just fields)
    │   ├── mod.rs              # Tells Rust what files are inside `models/`
    │   ├── transaction.rs      # What a single CAMS transaction looks like
    │   └── analytics.rs        # What the dashboard JSON output looks like
    │
    ├── repository/             # DATABASE LAYER (Only SQLite code lives here)
    │   ├── mod.rs
    │   ├── nav_repo.rs         # Fetches historical NAVs from amfi_nav.db
    │   └── portfolio_repo.rs   # Saves & reads user transactions in portfolio.db
    │
    ├── services/               # MATH & PARSING LAYER (Pure Rust logic)
    │   ├── mod.rs
    │   ├── cams_parser.rs      # Reads CAMS file -> turns it into Transaction structs
    │   └── report_service.rs   # Calculates XIRR, gains, category totals & chart points
    │
    └── api/                    # WEB LAYER (URLs that your frontend website calls)
        ├── mod.rs              # Maps URLs like "/api/dashboard" to functions
        ├── upload_handler.rs   # Handles uploading the CAMS file
        └── dashboard_handler.rs# Sends the summary & chart JSON to your website
