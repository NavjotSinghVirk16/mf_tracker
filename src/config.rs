use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub data_dir: PathBuf,
    pub static_dir: PathBuf,
    pub nav_db_path: PathBuf,
    pub auth_db_path: PathBuf,
    pub admin_user: String,
    pub admin_password: String,
    pub port: u16,
}

impl AppConfig {
    /// Loads configuration from environment variables.
    /// - `DATA_DIR`: defaults to `./data` locally (or `/data` in Docker).
    /// - `PORT`: defaults to `8080`.
    /// - `ADMIN_USER` & `ADMIN_PASSWORD`: required to derive the SQLCipher key for `auth.db`.
    pub fn from_env() -> Self {
        let data_dir = env::var("DATA_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./data"));

        fs::create_dir_all(&data_dir).unwrap_or_else(|e| {
            panic!(
                "Failed to create DATA_DIR at '{}': {}",
                data_dir.display(),
                e
            )
        });

        let admin_user = env::var("ADMIN_USER")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .expect("ADMIN_USER environment variable must be set to unlock auth.db");

        let admin_password = env::var("ADMIN_PASSWORD")
            .ok()
            .filter(|s| !s.is_empty())
            .expect("ADMIN_PASSWORD environment variable must be set to unlock auth.db");

        let static_dir = env::var("STATIC_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./static"));

        let port = env::var("PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(8080);

        Self {
            nav_db_path: data_dir.join("amfi_nav.db"),
            auth_db_path: data_dir.join("auth.db"),
            data_dir,
            static_dir,
            admin_user,
            admin_password,
            port,
        }
    }
}

impl AppConfig {
    pub fn loopback_url(path: &str) -> String {
        let port = env::var("PORT").unwrap_or_else(|_| "8077".to_string());
        let slash_path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        format!("http:{}{}{}:{}{}", "/", "/", "127.0.0.1", port.trim(), slash_path)
    }
}
