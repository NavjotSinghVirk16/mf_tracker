use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};
use tracing::{debug, info, warn};

#[derive(Debug, Clone, serde::Serialize)]
pub struct ConfigFieldSchema {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: &'static str,
    pub categories: Vec<&'static str>,
    pub group: &'static str,
    pub tier: &'static str,
    pub hot_reload: bool,
    pub secret: bool,
    pub options: Option<Vec<&'static str>>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<&'static str>,
    pub example: Option<&'static str>,
    pub doc_url: Option<&'static str>,
    pub deprecated_note: Option<&'static str>,
    pub env_var: Option<&'static str>,
    pub default_value: Value,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ModuleSchemaSpec {
    pub module: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub fields: Vec<ConfigFieldSchema>,
}

pub trait ModuleConfigSchema: Sized {
    fn module_schema() -> ModuleSchemaSpec;
}

static RAW_CFG_CACHE: OnceLock<RwLock<HashMap<PathBuf, (Option<SystemTime>, String)>>> = OnceLock::new();

std::thread_local! {
    static THREAD_CONFIG_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub fn with_isolated_test_config_dir(dir: &std::path::Path, copy_repo_configs: bool) {
    let _ = fs::create_dir_all(dir);
    if copy_repo_configs && let Ok(entries) = fs::read_dir("./config") {
        for ent in entries.flatten() {
            let p = ent.path();
            if p.extension().is_some_and(|e| e == "json") && let Some(name) = p.file_name() {
                let _ = fs::copy(&p, dir.join(name));
            }
        }
    }
    THREAD_CONFIG_DIR.with(|c| *c.borrow_mut() = Some(dir.to_path_buf()));
}

pub fn resolve_config_dir() -> PathBuf {
    if let Some(p) = THREAD_CONFIG_DIR.with(|c| c.borrow().clone()) {
        return p;
    }
    env::var("CONFIG_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./config"))
}

fn unwrap_raw_config_values(module: &str, raw: &str) -> Result<Map<String, Value>, String> {
    let parsed: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let obj = parsed.as_object().ok_or_else(|| "Top-level config must be a JSON object".to_string())?;
    let defaults = default_module_json(module).unwrap_or_default();
    let mut flat = Map::new();
    for (k, entry) in obj {
        let extracted = match entry.as_object().and_then(|m| m.get("value")) {
            Some(v) => v.clone(),
            None => entry.clone(),
        };
        if let Some(def_v) = defaults.get(k) {
            let ok = match def_v {
                Value::Bool(_) => extracted.is_boolean(),
                Value::Number(_) => extracted.is_number(),
                Value::String(_) => extracted.is_string(),
                Value::Array(_) => extracted.is_array(),
                _ => true,
            };
            if !ok {
                warn!(module, key = %k, "Invalid value type in JSON config; falling back to Rust default");
                flat.insert(k.clone(), def_v.clone());
                continue;
            }
        }
        flat.insert(k.clone(), extracted);
    }
    Ok(flat)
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
        if let Ok(mut guard) = cache.write() { guard.insert(path, (None, String::new())); }
        return T::default();
    }
    match fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|r| unwrap_raw_config_values(module_name, &r)) {
        Ok(flat) => {
            let flat_str = serde_json::to_string(&flat).unwrap_or_default();
            match serde_json::from_str::<T>(&flat_str) {
                Ok(cfg) => {
                    if let Ok(mut guard) = cache.write() { guard.insert(path, (mtime, flat_str)); }
                    debug!(module = module_name, "Loaded module JSON configuration");
                    cfg
                }
                Err(e) => { warn!(module = module_name, error = %e, "Malformed config fields; using defaults"); T::default() }
            }
        }
        Err(e) => { warn!(module = module_name, error = %e, "Malformed JSON config; falling back to defaults"); T::default() }
    }
}

pub fn list_registered_schemas() -> Vec<ModuleSchemaSpec> {
    use crate::{
        admin_ops::config::AdminOpsConfig, ai_assistant::config::AiAssistantConfig,
        auth::config::AuthModuleConfig, browser_auto::config::BrowserAutoConfig,
        cams_automation::config::CamsAutoConfig, cas_ingest::config::CasIngestConfig,
        nav_sync::config::NavSyncConfig, portfolio::config::PortfolioConfig,
    };
    vec![
        AuthModuleConfig::module_schema(),
        BrowserAutoConfig::module_schema(),
        CamsAutoConfig::module_schema(),
        PortfolioConfig::module_schema(),
        NavSyncConfig::module_schema(),
        AiAssistantConfig::module_schema(),
        CasIngestConfig::module_schema(),
        AdminOpsConfig::module_schema(),
    ]
}

pub fn default_module_json(module: &str) -> Result<Map<String, Value>, String> {
    let spec = list_registered_schemas().into_iter().find(|s| s.module == module)
        .ok_or_else(|| format!("Unknown config module '{module}'"))?;
    let mut map = Map::new();
    for f in spec.fields { map.insert(f.key.to_string(), f.default_value); }
    Ok(map)
}

pub fn build_rich_module_json(spec: &ModuleSchemaSpec, saved_values: Option<&Map<String, Value>>) -> Value {
    let mut out = Map::new();
    for f in &spec.fields {
        let val = saved_values.and_then(|m| m.get(f.key)).cloned().unwrap_or_else(|| f.default_value.clone());
        let mut entry = Map::new();
        entry.insert("value".into(), val);
        entry.insert("default".into(), f.default_value.clone());
        entry.insert("env".into(), f.env_var.map(|e| Value::String(e.into())).unwrap_or(Value::Null));
        entry.insert("type".into(), Value::String(f.kind.into()));
        entry.insert("categories".into(), serde_json::to_value(&f.categories).unwrap_or(Value::Null));
        entry.insert("group".into(), Value::String(f.group.into()));
        entry.insert("tier".into(), Value::String(f.tier.into()));
        entry.insert("hot_reload".into(), Value::Bool(f.hot_reload));
        entry.insert("secret".into(), Value::Bool(f.secret));
        entry.insert("options".into(), serde_json::to_value(&f.options).unwrap_or(Value::Null));
        entry.insert("min".into(), serde_json::to_value(f.min).unwrap_or(Value::Null));
        entry.insert("max".into(), serde_json::to_value(f.max).unwrap_or(Value::Null));
        entry.insert("unit".into(), f.unit.map(|u| Value::String(u.into())).unwrap_or(Value::Null));
        entry.insert("example".into(), f.example.map(|e| Value::String(e.into())).unwrap_or(Value::Null));
        entry.insert("doc_url".into(), f.doc_url.map(|u| Value::String(u.into())).unwrap_or(Value::Null));
        entry.insert("deprecated_note".into(), f.deprecated_note.map(|n| Value::String(n.into())).unwrap_or(Value::Null));
        entry.insert("label".into(), Value::String(f.label.into()));
        entry.insert("description".into(), Value::String(f.description.into()));
        out.insert(f.key.to_string(), Value::Object(entry));
    }
    Value::Object(out)
}

fn save_rolling_backup(dir: &Path, module: &str, raw: &str) {
    let bak_dir = dir.join(".bak");
    if fs::create_dir_all(&bak_dir).is_err() { return; }
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let _ = fs::write(bak_dir.join(format!("{module}.json.{ts}")), raw);
    if let Ok(entries) = fs::read_dir(&bak_dir) {
        let prefix = format!("{module}.json.");
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path())
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix))).collect();
        files.sort();
        while files.len() > 3 { let _ = fs::remove_file(files.remove(0)); }
    }
}

pub fn reconcile_all_configs(dir: &Path, overwrite: bool, keep_backups: bool) -> Result<(), String> {
    if fs::create_dir_all(dir).is_err() { return Ok(()); }
    for spec in list_registered_schemas() {
        let path = dir.join(format!("{}.json", spec.module));
        let existing_raw = fs::read_to_string(&path).ok();
        let saved_flat = if overwrite { None } else { existing_raw.as_deref().and_then(|r| unwrap_raw_config_values(spec.module, r).ok()) };
        let rendered = serde_json::to_string_pretty(&build_rich_module_json(&spec, saved_flat.as_ref())).map_err(|e| e.to_string())? + "\n";
        if existing_raw.as_deref() == Some(rendered.as_str()) { continue; }
        if let Some(ref prev) = existing_raw && keep_backups { save_rolling_backup(dir, spec.module, prev); }
        if let Err(e) = fs::write(&path, &rendered) { warn!(module = spec.module, error = %e, "Skipping config write (read-only mount?)"); }
        else { info!(module = spec.module, overwrite, "Reconciled module JSON configuration"); }
    }
    if let Ok(mut guard) = RAW_CFG_CACHE.get_or_init(|| RwLock::new(HashMap::new())).write() { guard.clear(); }
    Ok(())
}

pub fn generate_sample_env() -> String {
    let mut out = String::from(
        "# ==============================================================================\n\
         # MF Tracker — Environment Configuration (.env) [Auto-Synced from config.rs]\n\
         # ==============================================================================\n\
         # Precedence Order (highest -> lowest):\n\
         #   1. Environment variables set in this .env file (HARD LOCK — overrides JSON & UI)\n\
         #   2. JSON files inside HOST_CONFIG_DIR (config/<module>.json — HOT-RELOADABLE live)\n\
         #   3. Built-in Rust module defaults\n\
         # ==============================================================================\n\n\
         # 1. Core Server, Docker Volumes & Master Vault Encryption (REQUIRED)\n\
         ADMIN_USER=admin\n\
         ADMIN_PASSWORD=YourStrongAdminPassword123!\n\
         APP_VERSION=latest\n\
         TZ=Asia/Kolkata\n\
         HOST_BIND_IP=0.0.0.0\n\
         HOST_PORT=8077\n\
         PORT=8077\n\
         HOST_DATA_DIR=./data\n\
         HOST_CONFIG_DIR=./config\n\
         HOST_STATIC_DIR=./static\n\
         OVERWRITE_STATIC=true\n\
         OVERWRITE_CONFIG=false\n\
         # CORS_ORIGIN=https://example.com",
    );
    for (idx, spec) in list_registered_schemas().iter().enumerate() {
        out.push_str(&format!("# {}. {} ({}.json)\n", idx + 2, spec.title, spec.module));
        for f in &spec.fields {
            let Some(ev) = f.env_var else { continue; };
            let val_str = match &f.default_value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            out.push_str(&format!("# {}: {}\n", f.label, f.description));
            if ev == "RUST_LOG" || ev == "CASPARSER_BIN" {
                out.push_str(&format!("{ev}={val_str}\n"));
            } else {
                out.push_str(&format!("# {ev}={val_str}\n"));
            }
        }
        out.push('\n');
    }
    out
}

pub fn sync_static_dir_on_boot(static_dir: &Path) {
    let default_dir = Path::new("/app/default_static");
    if !default_dir.is_dir() { return; }
    let overwrite = env::var("OVERWRITE_STATIC").unwrap_or_else(|_| "true".into()).trim().eq_ignore_ascii_case("true");
    if static_dir.join("index.html").exists() && !overwrite { return; }
    fn copy_dir_rec(src: &Path, dst: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dst)?;
        for ent in fs::read_dir(src)?.flatten() {
            let ty = ent.file_type()?;
            let to = dst.join(ent.file_name());
            if ty.is_dir() { copy_dir_rec(&ent.path(), &to)?; } else { fs::copy(ent.path(), &to)?; }
        }
        Ok(())
    }
    if let Err(e) = copy_dir_rec(default_dir, static_dir) { warn!(error = %e, "Failed syncing static UI directory on boot"); }
    else { info!(?static_dir, "Synced default static UI assets"); }
}

impl ConfigFieldSchema {
    pub fn with_secret(mut self, v: bool) -> Self { self.secret = v; self }
    pub fn with_options(mut self, v: &[&'static str]) -> Self { self.options = Some(v.to_vec()); self }
    pub fn with_min(mut self, v: f64) -> Self { self.min = Some(v); self }
    pub fn with_max(mut self, v: f64) -> Self { self.max = Some(v); self }
    pub fn with_unit(mut self, v: &'static str) -> Self { self.unit = Some(v); self }
    pub fn with_example(mut self, v: &'static str) -> Self { self.example = Some(v); self }
    pub fn with_doc_url(mut self, v: &'static str) -> Self { self.doc_url = Some(v); self }
    pub fn with_deprecated_note(mut self, v: &'static str) -> Self { self.deprecated_note = Some(v); self }
}

pub trait ConfigEnvParse: Sized {
    fn apply_env_str(&mut self, raw: &str);
}
impl ConfigEnvParse for bool { fn apply_env_str(&mut self, raw: &str) { *self = raw.trim().eq_ignore_ascii_case("true"); } }
impl ConfigEnvParse for String { fn apply_env_str(&mut self, raw: &str) { *self = raw.trim().to_string(); } }
impl ConfigEnvParse for Option<String> {
    fn apply_env_str(&mut self, raw: &str) { let t = raw.trim(); *self = if t.is_empty() { None } else { Some(t.to_string()) }; }
}
macro_rules! impl_num_env {
    ($($t:ty),*) => { $( impl ConfigEnvParse for $t { fn apply_env_str(&mut self, raw: &str) { if let Ok(v) = raw.trim().parse() { *self = v; } } } )* };
}
impl_num_env!(u16, u32, u64, usize, i64, f64);
impl ConfigEnvParse for Vec<String> {
    fn apply_env_str(&mut self, raw: &str) {
        *self = serde_json::from_str(raw).unwrap_or_else(|_| raw.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
    }
}
impl ConfigEnvParse for Vec<u8> { fn apply_env_str(&mut self, raw: &str) { if let Ok(v) = serde_json::from_str(raw) { *self = v; } } }
impl ConfigEnvParse for Vec<f64> { fn apply_env_str(&mut self, raw: &str) { if let Ok(v) = serde_json::from_str(raw) { *self = v; } } }
impl ConfigEnvParse for Vec<crate::cas_ingest::config::TaxRateSlab> {
    fn apply_env_str(&mut self, raw: &str) { if let Ok(v) = serde_json::from_str(raw) { *self = v; } }
}

#[macro_export]
macro_rules! define_module_config {
    (@chain $e:expr,) => { $e };
    (@chain $e:expr, secret: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_secret($v), $($rk : $rv),*) };
    (@chain $e:expr, options: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_options($v), $($rk : $rv),*) };
    (@chain $e:expr, min: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_min($v as f64), $($rk : $rv),*) };
    (@chain $e:expr, max: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_max($v as f64), $($rk : $rv),*) };
    (@chain $e:expr, unit: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_unit($v), $($rk : $rv),*) };
    (@chain $e:expr, example: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_example($v), $($rk : $rv),*) };
    (@chain $e:expr, doc_url: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_doc_url($v), $($rk : $rv),*) };
    (@chain $e:expr, deprecated_note: $v:expr $(, $rk:ident : $rv:expr)*) => { $crate::define_module_config!(@chain $e.with_deprecated_note($v), $($rk : $rv),*) };
    (
        module: $mod_name:expr, title: $title:expr, description: $desc:expr,
        struct $StructName:ident {
            $( $field:ident : $ftype:ty = $def:expr => {
                kind: $kind:expr, categories: $cats:expr, group: $grp:expr, tier: $tier:expr,
                hot_reload: $hr:expr, env: $env:expr, label: $lbl:expr, description: $fdesc:expr
                $(, $opt_k:ident : $opt_v:expr )* $(,)?
            } ),* $(,)?
        }
    ) => {
        #[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
        #[serde(default)]
        pub struct $StructName { $( pub $field: $ftype, )* }
        impl Default for $StructName { fn default() -> Self { Self { $( $field: $def, )* } } }
        impl $StructName {
            pub fn load() -> Self {
                let mut cfg: Self = $crate::state::load_module_config($mod_name);
                $(
                    let ev_opt: Option<&'static str> = $env;
                    if let Some(ev) = ev_opt
                        && let Ok(raw) = std::env::var(ev)
                        && !raw.trim().is_empty()
                    {
                        $crate::state::ConfigEnvParse::apply_env_str(&mut cfg.$field, &raw);
                    }
                )*
                cfg
            }
        }
        impl $crate::state::ModuleConfigSchema for $StructName {
            fn module_schema() -> $crate::state::ModuleSchemaSpec {
                let d = Self::default();
                let fields = vec![ $( $crate::define_module_config!(@chain $crate::state::ConfigFieldSchema {
                    key: stringify!($field), label: $lbl, description: $fdesc,
                    kind: $kind, categories: $cats.to_vec(), group: $grp, tier: $tier,
                    hot_reload: $hr, secret: false, options: None, min: None, max: None,
                    unit: None, example: None, doc_url: None, deprecated_note: None, env_var: $env,
                    default_value: serde_json::to_value(&d.$field).unwrap_or(serde_json::Value::Null),
                }, $($opt_k : $opt_v),*) ),* ];
                $crate::state::ModuleSchemaSpec { module: $mod_name, title: $title, description: $desc, fields }
            }
        }
    };
}
