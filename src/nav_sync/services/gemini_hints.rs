use crate::nav_sync::repository::isin_links::{IsinAiHint, PendingIsinLinkGroupDto};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
struct RawHintItem {
    isin: String,
    #[serde(default)]
    recommended_mode: String,
    #[serde(default)]
    recommended_codes: Vec<i64>,
    #[serde(default)]
    confidence: String,
    #[serde(default)]
    reason: String,
}

pub fn build_gemini_isin_prompt(groups: &[PendingIsinLinkGroupDto]) -> String {
    let compact: Vec<serde_json::Value> = groups.iter().map(|g| {
        let cands: Vec<serde_json::Value> = g.candidates.iter().map(|c| serde_json::json!({
            "scheme_code": c.scheme_code, "scheme_name": c.scheme_name, "amc": c.amc_name,
            "plan": c.plan, "option": c.option, "isin_growth": c.isin_growth, "isin_reinv": c.isin_reinv,
            "status": c.scheme_status, "min_nav_date": c.min_nav_date, "max_nav_date": c.max_nav_date, "latest_nav": c.latest_nav
        })).collect();
        serde_json::json!({ "isin": g.isin, "conflict_reason": g.reason, "candidates": cands })
    }).collect();
    format!(
        "You are an Indian mutual fund AMFI scheme master expert. For each ambiguous ISIN below, decide whether a portfolio tracker should link ONE primary scheme_code ('single') or stitch multiple scheme_codes chronologically ('stitch', ordered newest-first). Return ONLY a valid JSON array with objects: {{\"isin\":\"...\",\"recommended_mode\":\"single|stitch\",\"recommended_codes\":[12345],\"confidence\":\"high|medium|low\",\"reason\":\"concise 1-sentence reason\"}}.\n\nData:\n{}",
        serde_json::to_string(&compact).unwrap_or_default()
    )
}

pub fn parse_gemini_hints_json(raw: &str) -> Result<HashMap<String, IsinAiHint>, String> {
    let cleaned = raw.trim().trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    let start = cleaned.find('[').ok_or_else(|| "Response did not contain a JSON array".to_string())?;
    let end = cleaned.rfind(']').ok_or_else(|| "Response JSON array was incomplete".to_string())?;
    let items: Vec<RawHintItem> = serde_json::from_str(&cleaned[start..=end]).map_err(|e| format!("Invalid hint JSON: {e}"))?;
    let mut out = HashMap::new();
    for it in items {
        let isin = it.isin.trim().to_uppercase();
        if isin.is_empty() || it.recommended_codes.is_empty() { continue; }
        let mode = if it.recommended_mode.trim().eq_ignore_ascii_case("stitch") { "stitch" } else { "single" };
        let conf = match it.confidence.trim().to_ascii_lowercase().as_str() {
            "high" => "high", "low" => "low", _ => "medium",
        };
        out.insert(isin, IsinAiHint {
            recommended_mode: mode.into(),
            recommended_codes: it.recommended_codes,
            confidence: conf.into(),
            reason: it.reason.trim().to_string(),
        });
    }
    Ok(out)
}
