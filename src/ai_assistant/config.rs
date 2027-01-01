crate::define_module_config! {
    module: "ai_assistant",
    title: "Gemini AI Assistant",
    description: "Server fallback Gemini API key, primary/fallback models, and retry settings.",
    struct AiAssistantConfig {
        allow_server_key_fallback: bool = false => { kind: "bool", categories: &["AI Assistant"], group: "primary", tier: "regular", hot_reload: true, env: Some("AI_ALLOW_SERVER_FALLBACK"), label: "Allow Server Key Fallback for Users", description: "Allow users without a personal Gemini key to use the server fallback key." },
        gemini_api_key: String = String::new() => { kind: "string", categories: &["AI Assistant"], group: "primary", tier: "regular", hot_reload: true, env: Some("AI_GEMINI_API_KEY"), label: "Server Fallback Gemini API Key", description: "Optional server-wide Google AI Studio key used when personal user keys are absent.", secret: true, example: "AIzaSy...", doc_url: concat!("https:", "/", "/aistudio", ".", "google", ".", "com/apikey") },
        gemini_model: String = "gemini-3.5-flash-lite".to_string() => { kind: "string", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: Some("AI_GEMINI_MODEL"), label: "Primary Gemini Model ID", description: "Primary Gemini model identifier used for structured JSON hints.", example: "gemini-3.5-flash-lite" },
        fallback_models: Vec<String> = vec!["gemini-2.5-flash-lite".to_string(), "gemini-2.5-flash".to_string()] => { kind: "string_array", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Fallback Gemini Models", description: "Ordered fallback models tried automatically on HTTP 503/429 overload." },
        http_timeout_secs: u64 = 45 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Gemini HTTP Timeout", description: "Request timeout for Gemini API calls.", min: 5.0, max: 300.0, unit: "secs" },
        max_retries: u32 = 3 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Max Retry Attempts per Model", description: "Maximum retry attempts per Gemini model before falling back.", min: 1.0, max: 10.0 },
        retry_backoff_base_secs: u64 = 2 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Retry Backoff Base", description: "Base exponential backoff delay between retries.", min: 1.0, max: 60.0, unit: "secs" },
        isin_batch_chunk_size: usize = 60 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Gemini ISIN Batch Chunk Size", description: "Maximum pending ISINs sent per Gemini API request.", min: 5.0, max: 200.0 },
        copy_prompt_limit: usize = 25 => { kind: "int", categories: &["AI Assistant"], group: "advanced", tier: "advanced", hot_reload: true, env: None, label: "Manual Copy-Prompt ISIN Limit", description: "Maximum ISINs included when copying a manual Gemini prompt.", min: 5.0, max: 100.0 },
    }
}

 