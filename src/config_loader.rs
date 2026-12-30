use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;
use std::{env, fs};
use tracing::{debug, warn};

static RAW_CFG_CACHE: OnceLock<RwLock<HashMap<PathBuf, (Option<SystemTime>, String)>>> = OnceLock::new();

pub fn resolve_config_dir() -> PathBuf {
    env::var("CONFIG_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./config"))
}

pub fn load_module_config<T>(module_name: &str) -> T
where
    T: DeserializeOwned + Default,
{
    let path = resolve_config_dir().join(format!("{module_name}.json"));
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    let cache = RAW_CFG_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(guard) = cache.read()
        && let Some((cached_mt, cached_raw)) = guard.get(&path)
        && *cached_mt == mtime
    {
        return if cached_raw.is_empty() { T::default() } else { serde_json::from_str(cached_raw).unwrap_or_default() };
    }

    if mtime.is_none() {
        if let Ok(mut guard) = cache.write() { guard.insert(path.clone(), (None, String::new())); }
        debug!(module = module_name, ?path, "Config file not found; using built-in defaults");
        return T::default();
    }

    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<T>(&raw) {
            Ok(cfg) => {
                if let Ok(mut guard) = cache.write() { guard.insert(path.clone(), (mtime, raw)); }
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

pub fn default_module_json(module: &str) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let val = match module {
        "auth" => serde_json::to_value(crate::auth::config::AuthModuleConfig::default()),
        "nav_sync" => serde_json::to_value(crate::nav_sync::config::NavSyncConfig::default()),
        "portfolio" => serde_json::to_value(crate::portfolio::config::PortfolioConfig::default()),
        "cas_ingest" => serde_json::to_value(crate::cas_ingest::config::CasIngestConfig::default()),
        "cams_automation" => serde_json::to_value(crate::cams_automation::config::CamsAutoConfig::default()),
        "browser_auto" => serde_json::to_value(crate::browser_auto::config::BrowserAutoConfig::default()),
        "admin_ops" => serde_json::to_value(crate::admin_ops::config::AdminOpsConfig::default()),
        _ => return Err(format!("Unknown config module '{module}'")),
    }.map_err(|e| e.to_string())?;
    Ok(val.as_object().cloned().unwrap_or_default())
}
