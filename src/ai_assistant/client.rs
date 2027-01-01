use super::config::AiAssistantConfig;
use crate::state::{AiKeySource, AiProvider, AiStatusInfo, AppState};
use std::{future::Future, pin::Pin, time::Duration};

pub fn sanitize_outbound_prompt(prompt: &str) -> Result<String, String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() { return Err("AI prompt must not be empty".into()); }
    for marker in ["portfolio_key_hex", "imap_app_password", "cas_pdf_password", "password_hash"] {
        if trimmed.to_ascii_lowercase().contains(marker) {
            return Err("Blocked outbound AI prompt containing restricted secret identifier".into());
        }
    }
    Ok(trimmed.to_string())
}

pub fn extract_json_payload(raw: &str) -> Result<String, String> {
    let cleaned = raw.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let arr_s = cleaned.find('[');
    let obj_s = cleaned.find('{');
    let (start, end_ch) = match (arr_s, obj_s) {
        (Some(a), Some(o)) if a < o => (a, ']'),
        (Some(a), None) => (a, ']'),
        (_, Some(o)) => (o, '}'),
        _ => return Err("Gemini response did not contain a JSON object or array".into()),
    };
    let end = cleaned.rfind(end_ch).ok_or_else(|| "Incomplete JSON payload from Gemini".to_string())?;
    Ok(cleaned[start..=end].to_string())
}

pub async fn generate_gemini_json(cfg: &AiAssistantConfig, api_key: &str, prompt: &str) -> Result<String, String> {
    let clean_prompt = sanitize_outbound_prompt(prompt)?;
    let key = api_key.trim();
    if key.is_empty() {
        return Err("No Gemini API key available. Add your free key in Settings -> Profile or use Copy/Paste JSON.".into());
    }
    let mut models = vec![if cfg.gemini_model.trim().is_empty() { AiAssistantConfig::default().gemini_model } else { cfg.gemini_model.trim().to_string() }];
    for m in &cfg.fallback_models {
        let t = m.trim();
        if !t.is_empty() && !models.iter().any(|x| x == t) { models.push(t.to_string()); }
    }
    let host = concat!("generativelanguage", ".", "googleapis", ".", "com");
    let client = reqwest::Client::builder().timeout(Duration::from_secs(cfg.http_timeout_secs.max(5))).build().map_err(|e| e.to_string())?;
    let body = serde_json::json!({ "contents": [{ "parts": [{ "text": clean_prompt }] }], "generationConfig": { "temperature": 0.1, "responseMimeType": "application/json" } });
    let max_attempts = cfg.max_retries.max(1);
    let base_secs = cfg.retry_backoff_base_secs.max(1);
    let mut last_err = String::from("Gemini request failed");
    for model in models {
        let url = format!("{}{}{}/v1beta/models/{}:generateContent", "https:", "//", host, model);
        for attempt in 1..=max_attempts {
            match client.post(&url).header("x-goog-api-key", key).json(&body).send().await {
                Ok(resp) if resp.status().is_success() => {
                    let val: serde_json::Value = resp.json().await.map_err(|e| format!("Gemini JSON decode error: {e}"))?;
                    let text = val["candidates"][0]["content"]["parts"][0]["text"].as_str().ok_or_else(|| "Gemini returned empty candidate text".to_string())?;
                    return extract_json_payload(text);
                }
                Ok(resp) => {
                    let code = resp.status().as_u16();
                    let txt = resp.text().await.unwrap_or_default();
                    last_err = format!("Gemini ({model}) HTTP {code}: {}", txt.chars().take(180).collect::<String>());
                    if matches!(code, 429 | 500 | 502 | 503 | 504) && attempt < max_attempts {
                        tokio::time::sleep(Duration::from_secs(base_secs * (1_u64 << (attempt - 1)))).await;
                        continue;
                    }
                    break;
                }
                Err(e) => {
                    last_err = format!("Gemini ({model}) network error: {e}");
                    if attempt < max_attempts {
                        tokio::time::sleep(Duration::from_secs(base_secs * (1_u64 << (attempt - 1)))).await;
                        continue;
                    }
                    break;
                }
            }
        }
    }
    Err(last_err)
}

pub struct DirectAiAssistantProvider;

impl AiProvider for DirectAiAssistantProvider {
    fn status_for_user(&self, state: &AppState, user_id: &str) -> AiStatusInfo {
        let cfg = AiAssistantConfig::load();
        let user_key = state.identity_provider.as_deref().and_then(|id| id.get_user_gemini_key(user_id)).unwrap_or_default();
        let server_avail = cfg.allow_server_key_fallback && !cfg.gemini_api_key.trim().is_empty();
        let source = if !user_key.trim().is_empty() { AiKeySource::UserKey } else if server_avail { AiKeySource::ServerFallback } else { AiKeySource::None };
        AiStatusInfo { available: source != AiKeySource::None, source, server_fallback_available: server_avail, model: cfg.gemini_model, copy_prompt_limit: cfg.copy_prompt_limit.max(1) }
    }

    fn generate_structured_json(&self, state: &AppState, user_id: &str, prompt: &str) -> Pin<Box<dyn Future<Output = Result<String, String>> + Send>> {
        let cfg = AiAssistantConfig::load();
        let user_key = state.identity_provider.as_deref().and_then(|id| id.get_user_gemini_key(user_id)).unwrap_or_default();
        let key = if !user_key.trim().is_empty() { user_key } else if cfg.allow_server_key_fallback { cfg.gemini_api_key.clone() } else { String::new() };
        let prompt_owned = prompt.to_string();
        Box::pin(async move { generate_gemini_json(&cfg, &key, &prompt_owned).await })
    }
}
