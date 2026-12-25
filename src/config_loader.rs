use serde::de::DeserializeOwned;
use std::path::PathBuf;
use std::{env, fs};
use tracing::{debug, warn};

/// Loads `<CONFIG_DIR>/<module_name>.json` (default `CONFIG_DIR=./config`),
/// deserializing into `T` (which should use `#[serde(default)]` so missing fields
/// fall back to `T::default()`). If the file does not exist, returns `T::default()`.
pub fn load_module_config<T>(module_name: &str) -> T
where
    T: DeserializeOwned + Default,
{
    let dir = env::var("CONFIG_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./config"));

    let path = dir.join(format!("{module_name}.json"));
    if !path.exists() {
        debug!(module = module_name, ?path, "Config file not found; using built-in defaults");
        return T::default();
    }

    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<T>(&raw) {
            Ok(cfg) => {
                debug!(module = module_name, ?path, "Loaded module JSON configuration");
                cfg
            }
            Err(e) => {
                warn!(module = module_name, ?path, error = %e, "Malformed JSON config; falling back to defaults");
                T::default()
            }
        },
        Err(e) => {
            warn!(module = module_name, ?path, error = %e, "Failed reading config file; falling back to defaults");
            T::default()
        }
    }
}
