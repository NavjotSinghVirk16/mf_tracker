use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{env, fs, path::PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct ConfigFieldMeta {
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
    pub env_locked: bool,
    pub env_value: Option<String>,
    pub value: Value,
    pub default_value: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleConfigSection {
    pub module: &'static str,
    pub title: &'static str,
    pub file_name: String,
    pub description: &'static str,
    pub diagnostics: Vec<String>,
    pub fields: Vec<ConfigFieldMeta>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateModuleConfigRequest {
    pub values: Map<String, Value>,
}

fn config_dir() -> PathBuf {
    crate::state::resolve_config_dir()
}

fn env_override_str(var_opt: Option<&'static str>) -> Option<String> {
    env::var(var_opt?).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_saved_flat_values(dir: &PathBuf, module: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let Ok(raw) = fs::read_to_string(dir.join(format!("{module}.json"))) else { return out; };
    let Ok(Value::Object(disk_map)) = serde_json::from_str::<Value>(&raw) else { return out; };
    for (k, v) in disk_map {
        let extracted = v.as_object().and_then(|m| m.get("value")).cloned().unwrap_or(v);
        out.insert(k, extracted);
    }
    out
}

fn build_diagnostics(module: &str, merged: &Map<String, Value>) -> Vec<String> {
    let mut notes = Vec::new();
    if module == "browser_auto" {
        let env_en = env_override_str(Some("BROWSER_AUTO_ENABLED"));
        let en = env_en.as_ref().map(|v| v.eq_ignore_ascii_case("true")).unwrap_or_else(|| merged.get("enabled").and_then(Value::as_bool).unwrap_or(false));
        let mode = env_override_str(Some("BROWSER_MODE")).map(|v| v.to_lowercase()).unwrap_or_else(|| merged.get("mode").and_then(Value::as_str).unwrap_or("none").to_lowercase());
        let bin = env_override_str(Some("BROWSER_CHROMIUM_BIN")).unwrap_or_else(|| merged.get("chromium_bin").and_then(Value::as_str).unwrap_or("/usr/bin/chromium-headless-shell").to_string());
        if !en && env_en.is_some() { notes.push("Browser automation is hard-locked OFF by .env (BROWSER_AUTO_ENABLED=false).".into()); }
        if !matches!(mode.as_str(), "container" | "host" | "bundled") {
            notes.push("BROWSER_MODE is 'none': the Request New CAS button stays hidden in the UI until mode is set to container, host, or bundled.".into());
        } else if mode == "bundled" && !std::path::Path::new(&bin).exists() {
            notes.push(format!("Bundled mode selected, but binary '{bin}' was not found in this container (rebuild with INSTALL_CHROMIUM=true)."));
        }
    } else if module == "cams_automation" {
        let env_en = env_override_str(Some("CAMS_AUTO_ENABLED"));
        let en = env_en.as_ref().map(|v| v.eq_ignore_ascii_case("true")).unwrap_or_else(|| merged.get("enabled").and_then(Value::as_bool).unwrap_or(true));
        if !en && env_en.is_some() { notes.push("Background IMAP polling is hard-locked OFF by .env (CAMS_AUTO_ENABLED=false).".into()); }
    }
    notes
}
pub fn list_all_module_configs() -> Result<Vec<ModuleConfigSection>, String> {
    let dir = config_dir();
    let mut sections = Vec::new();
    for spec in crate::state::list_registered_schemas() {
        let mut merged = crate::state::default_module_json(spec.module)?;
        for (k, v) in read_saved_flat_values(&dir, spec.module) { merged.insert(k, v); }
        let diagnostics = build_diagnostics(spec.module, &merged);
        let fields = spec.fields.into_iter().filter(|f| f.kind != "hidden").map(|f| {
            let env_val = env_override_str(f.env_var);
            let cur_v = merged.get(f.key).cloned().unwrap_or_else(|| f.default_value.clone());
            ConfigFieldMeta {
                key: f.key, label: f.label, description: f.description, kind: f.kind,
                categories: f.categories, group: f.group, tier: f.tier, hot_reload: f.hot_reload,
                secret: f.secret, options: f.options, min: f.min, max: f.max, unit: f.unit,
                example: f.example, doc_url: f.doc_url, deprecated_note: f.deprecated_note,
                env_var: f.env_var, env_locked: env_val.is_some(), env_value: env_val,
                value: cur_v, default_value: f.default_value,
            }
        }).collect();
        sections.push(ModuleConfigSection { module: spec.module, title: spec.title, file_name: format!("{}.json", spec.module), description: spec.description, diagnostics, fields });
    }
    Ok(sections)
}

pub fn update_module_config(module: &str, updates: &Map<String, Value>) -> Result<ModuleConfigSection, String> {
    let spec = crate::state::list_registered_schemas().into_iter().find(|s| s.module == module)
        .ok_or_else(|| format!("Unknown config module '{module}'"))?;
    let dir = config_dir();
    let mut flat = read_saved_flat_values(&dir, module);
    for (k, new_val) in updates {
        let Some(f) = spec.fields.iter().find(|sf| sf.key == k && sf.kind != "hidden") else { return Err(format!("Unknown setting '{k}'")); };
        if let Some(ev) = f.env_var && env_override_str(Some(ev)).is_some() { return Err(format!("Setting '{k}' is locked by .env ({ev}); comment it out in .env to edit from UI.")); }
        let valid = match f.kind {
            "bool" => new_val.is_boolean(),
            "int" => new_val.as_i64().is_some() || new_val.as_u64().is_some(),
            "float" => new_val.as_f64().is_some_and(f64::is_finite),
            "date" => new_val.as_str().is_some_and(|s| chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").is_ok()),
            "time" => new_val.as_str().is_some_and(|s| chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M").is_ok() || chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M:%S").is_ok()),
            "email" => new_val.as_str().is_some_and(|s| s.trim().is_empty() || s.trim().contains('@')),
            "url" => new_val.as_str().is_some_and(|s| { let t = s.trim(); t.is_empty() || t.starts_with(concat!("http:", "/", "/")) || t.starts_with(concat!("https:", "/", "/")) || t.starts_with("ws://") || t.starts_with("wss://") }),
            "select" | "mode_select" => new_val.is_string() && f.options.as_ref().is_none_or(|opts| opts.contains(&new_val.as_str().unwrap_or(""))),
            "multi_select" | "string_array" => new_val.as_array().is_some_and(|a| a.iter().all(Value::is_string) && f.options.as_ref().is_none_or(|opts| a.iter().all(|v| opts.contains(&v.as_str().unwrap_or(""))))),
            "int_array" => new_val.as_array().is_some_and(|a| a.iter().all(|x| x.as_i64().is_some())),
            "float_array" => new_val.as_array().is_some_and(|a| a.iter().all(|x| x.as_f64().is_some())),
            "json_array" => new_val.as_array().is_some_and(|a| a.iter().all(Value::is_object)),
            _ => new_val.is_string(),
        };
        if !valid { return Err(format!("Invalid value for '{k}' (expected {})", f.kind)); }
        if let Some(n) = new_val.as_f64() {
            if let Some(lo) = f.min && n < lo { return Err(format!("'{k}' must be >= {lo}")); }
            if let Some(hi) = f.max && n > hi { return Err(format!("'{k}' must be <= {hi}")); }
        }
        flat.insert(k.clone(), new_val.clone());
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating config directory: {e}"))?;
    let rich = crate::state::build_rich_module_json(&spec, Some(&flat));
    fs::write(dir.join(format!("{module}.json")), serde_json::to_string_pretty(&rich).map_err(|e| e.to_string())? + "\n")
        .map_err(|e| format!("Failed writing {module}.json: {e}"))?;
    list_all_module_configs()?.into_iter().find(|s| s.module == module).ok_or_else(|| "Reload failed".into())
}
