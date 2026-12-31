use serde::{Deserialize, Serialize};
use std::env;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiAssistantConfig {
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub fallback_models: Vec<String>,
    pub allow_server_key_fallback: bool,
    pub http_timeout_secs: u64,
    pub max_retries: u32,
    pub retry_backoff_base_secs: u64,
}

impl Default for AiAssistantConfig {
    fn default() -> Self {
        Self {
            gemini_api_key: String::new(),
            gemini_model: "gemini-3.5-flash-lite".to_string(),
            fallback_models: vec!["gemini-2.5-flash-lite".to_string(), "gemini-2.5-flash".to_string()],
            allow_server_key_fallback: true,
            http_timeout_secs: 45,
            max_retries: 3,
            retry_backoff_base_secs: 2,
        }
    }
}

impl AiAssistantConfig {
    pub fn load() -> Self {
        let mut cfg: Self = crate::config_loader::load_module_config("ai_assistant");
        if let Some(v) = env::var("AI_GEMINI_API_KEY").or_else(|_| env::var("NAV_GEMINI_API_KEY")).ok().filter(|s| !s.trim().is_empty()) {
            cfg.gemini_api_key = v.trim().to_string();
        }
        if let Some(v) = env::var("AI_GEMINI_MODEL").or_else(|_| env::var("NAV_GEMINI_MODEL")).ok().filter(|s| !s.trim().is_empty()) {
            cfg.gemini_model = v.trim().to_string();
        }
        if let Ok(v) = env::var("AI_ALLOW_SERVER_FALLBACK")
            && !v.trim().is_empty()
        {
            cfg.allow_server_key_fallback = v.trim().eq_ignore_ascii_case("true");
        }
        cfg
    }
}
