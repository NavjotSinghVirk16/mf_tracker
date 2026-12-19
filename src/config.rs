use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub nav_db_path: PathBuf,
    pub portfolio_db_path: PathBuf,
    pub port: u16,
}

impl AppConfig {
    /// Loads configuration from environment variables with sensible local defaults.
    /// - `DATA_DIR`: defaults to `./data` when running locally outside Docker, or `/data` in Docker.
    /// - `PORT`: defaults to `8080`.
    pub fn from_env() -> Self {
        let data_dir = env::var("DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data"));

        // Ensure the storage directory exists before SQLite tries to open/create `.db` files
        fs::create_dir_all(&data_dir).unwrap_or_else(|e| {
            panic!(
                "Failed to create DATA_DIR at '{}': {}",
                data_dir.display(),
                e
            )
        });

        let port = env::var("PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(8080);

        Self {
            nav_db_path: data_dir.join("nav_data.db"),
            portfolio_db_path: data_dir.join("portfolio.db"),
            data_dir,
            port,
        }
    }
}
