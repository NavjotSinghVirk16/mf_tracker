use std::env;

crate::define_module_config! {
    module: "ai_assistant",
    title: "Gemini AI Assistant",
    description: "Server fallback Gemini API key, primary/fallback models, and retry settings.",
    struct AiAssistantConfig {
        allow_server_key_fallback: bool = true => { kind: "bool", categories: &["AI Assistant"], group: "primary", tier: "regular", hot_reload: true, env: Some("AI_ALLOW_SERVER_FALLBACK"), label: "Allow Server Key Fallback for Users", description: "Allow users without a personal Gemini key to use the server fallback key." },
        gemini_api_key: String = String::new() => { kind: "string", categories: &["AI Assistant"], group: "primary", tier: "regular", hot_reload: true, env: Some("AI_GEMINI_API_KEY"), label: "Server Fallback Gemini API Key", description: "Optional server-wide Google AI Studio key used when personal user keys are absent.", secret: true, example: "AIzaSy...", doc_url: "https://google.com" },
        gemini_model: String = "gemini-3.5-flash-lite".to_string() => { kind: "string", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AI_GEMINI_MODEL"), label: "Primary Gemini Model ID", description: "Primary Gemini model identifier used for structured JSON hints.", example: "gemini-3.5-flash-lite" },
        fallback_models: Vec<String> = vec!["gemini-2.5-flash-lite".to_string(), "gemini-2.5-flash".to_string()] => { kind: "string_array", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Fallback Gemini Models", description: "Ordered fallback models tried automatically on HTTP 503/429 overload." },
        http_timeout_secs: u64 = 45 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Gemini HTTP Timeout", description: "Request timeout for Gemini API calls.", min: 5.0, max: 300.0, unit: "secs" },
        max_retries: u32 = 3 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Max Retry Attempts per Model", description: "Maximum retry attempts per Gemini model before falling back.", min: 1.0, max: 10.0 },
        retry_backoff_base_secs: u64 = 2 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Retry Backoff Base", description: "Base exponential backoff delay between retries.", min: 1.0, max: 60.0, unit: "secs" },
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
