// `Arc` = Atomic Reference Counter. Think of it as a smart pointer that lets
// multiple web requests share the exact same database connection without copying it.
use std::sync::{Arc, Mutex};

// `Connection` is the actual SQLite database handle from the `rusqlite` crate.
use rusqlite::Connection;

// `#[derive(Clone)]` tells Rust to automatically generate a `.clone()` method.
// Cloning an `Arc` is super cheap—it only copies the pointer, NOT the database!
#[derive(Clone)]
pub struct AppState {
    // `Mutex` = Mutual Exclusion lock. Only one web request can run a SQL query
    // at a time, preventing "database is locked" crashes.
    pub portfolio_db: Arc<Mutex<Connection>>,
    pub nav_db: Arc<Mutex<Connection>>,
}
