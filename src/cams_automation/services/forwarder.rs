use crate::cams_automation::config::CamsAutoConfig;
use reqwest::multipart::{Form, Part};

async fn resolve_session_token(
    client: &reqwest::Client,
    cfg: &CamsAutoConfig,
) -> Result<(String, bool), String> {
    if let Some(tok) = &cfg.auth_bearer_token {
        return Ok((tok.clone(), false));
    }
    let (Some(uid), Some(pwd)) = (&cfg.vault_user, &cfg.vault_password) else {
        return Err("Set CAMS_VAULT_USER and CAMS_VAULT_PASSWORD to authenticate upload".into());
    };
    let login_url = cfg.target_upload_url.replace("/api/cas/upload", "/api/auth/login");
    let res = client
        .post(&login_url)
        .json(&serde_json::json!({ "user_id": uid, "password": pwd }))
        .send()
        .await
        .map_err(|e| format!("Vault login request failed: {e}"))?;

    if !res.status().is_success() {
        let body = res.text().await.unwrap_or_default();
        return Err(format!("Vault login failed: {body}"));
    }
    let json: serde_json::Value = res.json().await.map_err(|e| format!("Invalid login JSON: {e}"))?;
    let tok = json["token"]
        .as_str()
        .ok_or_else(|| "Login response missing token".to_string())?;
    Ok((tok.to_string(), true))
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ForwardUploadResult {
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

pub async fn forward_pdf_to_app(
    client: &reqwest::Client,
    cfg: &CamsAutoConfig,
    filename: String,
    pdf_bytes: Vec<u8>,
) -> Result<ForwardUploadResult, String> {
    let (token, owns_session) = resolve_session_token(client, cfg).await?;

    let file_part = Part::bytes(pdf_bytes)
        .file_name(filename)
        .mime_str("application/pdf")
        .map_err(|e| format!("Failed creating multipart PDF part: {e}"))?;

    let mut form = Form::new().part(cfg.file_field_name.clone(), file_part);
    if let (Some(field), Some(pwd)) = (&cfg.password_field_name, &cfg.cas_pdf_password) {
        form = form.text(field.clone(), pwd.clone());
    }

    let resp = client
        .post(&cfg.target_upload_url)
        .bearer_auth(&token)
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("POST to {} failed: {e}", cfg.target_upload_url))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();

    if owns_session {
        let logout_url = cfg.target_upload_url.replace("/api/cas/upload", "/api/auth/logout");
        let _ = client.post(&logout_url).bearer_auth(&token).send().await;
    }

    if !status.is_success() {
        return Err(format!("CAS upload endpoint returned HTTP {status}: {body}"));
    }
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    Ok(ForwardUploadResult {
        total_parsed: parsed["total_parsed"].as_u64().unwrap_or(0) as usize,
        inserted_count: parsed["inserted_count"].as_u64().unwrap_or(0) as usize,
        skipped_duplicates: parsed["skipped_duplicates"].as_u64().unwrap_or(0) as usize,
    })
}
