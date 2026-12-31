use super::driver::ManagedBrowserSession;
use crate::browser_auto::config::BrowserAutoConfig;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::sleep;

#[derive(Debug, Clone, Deserialize)]
pub struct CamsPortalRequest {
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub pan: String,
    #[serde(default)]
    pub pdf_password: String,
    #[serde(default)]
    pub from_date: Option<String>,
    #[serde(default)]
    pub to_date: Option<String>,
    #[serde(default)]
    pub dry_run: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CamsPortalResponse {
    pub submitted: bool,
    pub from_date: String,
    pub to_date: String,
    pub email: String,
    pub message: String,
}
fn parse_cas_req_date(raw: &str, label: &str) -> Result<chrono::NaiveDate, String> {
    let s = raw.trim();
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .or_else(|_| chrono::NaiveDate::parse_from_str(s, "%d-%b-%Y"))
        .map_err(|_| format!("Invalid {label} '{s}': expected YYYY-MM-DD or DD-MMM-YYYY"))
}

pub async fn submit_cams_portal_form(cfg: &BrowserAutoConfig, req: &CamsPortalRequest) -> Result<CamsPortalResponse, String> {
    let today = crate::utils::today_configured_tz();
    let min_from = chrono::NaiveDate::parse_from_str(cfg.min_from_date.trim(), "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::NaiveDate::from_ymd_opt(1970, 1, 1).unwrap());
    let from_d = match req.from_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => parse_cas_req_date(s, "From Date")?,
        None => today - chrono::Duration::days(cfg.lookback_days.max(1)),
    };
    let to_d = match req.to_date.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => parse_cas_req_date(s, "To Date")?,
        None => today,
    };
    if from_d < min_from {
        return Err(format!("From Date ({from_d}) cannot be earlier than {}.", min_from.format("%Y-%m-%d")));
    }
    if to_d > today {
        return Err(format!("To Date ({to_d}) cannot be after today ({}).", today.format("%Y-%m-%d")));
    }
    if from_d > to_d {
        return Err(format!("From Date ({from_d}) cannot be after To Date ({to_d})."));
    }
    let resolved = CamsPortalRequest {
        email: req.email.trim().to_string(),
        pan: req.pan.trim().to_uppercase(),
        pdf_password: req.pdf_password.trim().to_string(),
        from_date: Some(from_d.format("%d-%b-%Y").to_string()),
        to_date: Some(to_d.format("%d-%b-%Y").to_string()),
        dry_run: Some(req.dry_run.unwrap_or(cfg.dry_run)),
    };
    if resolved.email.is_empty() || resolved.pan.len() != 10 || resolved.pdf_password.is_empty() {
        return Err("Email, 10-character PAN, and CAS PDF Password are all required.".into());
    }
    let (session, page) = ManagedBrowserSession::open(cfg).await?;
    let outcome = run_portal_steps(cfg, &page, &resolved).await;
    session.close().await;
    outcome
}

async fn run_portal_steps(cfg: &BrowserAutoConfig, page: &chromiumoxide::Page, req: &CamsPortalRequest) -> Result<CamsPortalResponse, String> {
    let from_dt = req.from_date.as_deref().unwrap_or_default();
    let to_dt = req.to_date.as_deref().unwrap_or_default();
    let url = cfg.cams_portal_url.trim();
    tracing::info!(%url, from = %from_dt, to = %to_dt, "Opening CAMS CAS portal in browser");
    page.goto(url).await.map_err(|e| format!("Failed loading CAMS portal: {e}"))?;
    sleep(Duration::from_secs(cfg.page_render_wait_secs)).await;
    let js = format!(
        r#"(async () => {{
            document.querySelectorAll('.modal button, .modal .close, [role="dialog"] button, [aria-label*="close" i]').forEach(b => {{ try {{ b.click(); }} catch {{}} }});
            document.querySelectorAll('.modal, .modal-backdrop, [role="dialog"]').forEach(m => m.remove());
            document.body.classList.remove('modal-open');

            const selectRadio = (txt) => {{
                const needle = txt.trim().toLowerCase();
                const radios = Array.from(document.querySelectorAll('input[type="radio"]'));
                const scored = radios.map(r => {{
                    const box = r.closest('mat-radio-button, .mat-mdc-radio-button, .form-check, label') || r.parentElement;
                    const labelTxt = (box?.textContent || '').trim().toLowerCase();
                    return {{ r, box, labelTxt, len: labelTxt.length }};
                }}).filter(x => x.labelTxt.includes(needle)).sort((a, b) => a.len - b.len);
                if (scored.length > 0) {{
                    const {{ r, box }} = scored[0];
                    if (box) box.click();
                    r.click();
                    r.checked = true;
                    r.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    r.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return r.checked;
                }}
                return false;
            }};
            const setInput = (sels, val) => {{
                for (const s of sels) {{
                    const el = document.querySelector(s);
                    if (el && !el.disabled) {{
                        el.removeAttribute('readonly');
                        el.focus();
                        const set = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
                        if (set) set.call(el, val); else el.value = val;
                        el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                        el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                        el.blur(); return true;
                    }}
                }} return false;
            }};
            const okStmt = selectRadio({stmt_j});
            const okPeriod = selectRadio({period_j});
            const okFolio = selectRadio({folio_j});
            await new Promise(r => setTimeout(r, 500));

            const okE = setInput({email_sels}, {email_j});
            const okP = setInput({pan_sels}, {pan_j});
            const pws = Array.from(document.querySelectorAll({pw_sel}));
            if (pws[0]) setInput([{pw_sel}], {pwd_j});
            if (pws[1]) {{
                const set = Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')?.set;
                if (set) set.call(pws[1], {pwd_j}); else pws[1].value = {pwd_j};
                pws[1].dispatchEvent(new Event('input', {{ bubbles: true }}));
                pws[1].dispatchEvent(new Event('change', {{ bubbles: true }}));
            }}
            setInput({from_sels}, {from_j});
            setInput({to_sels}, {to_j});
            const btnRe = new RegExp({sub_re}, 'i');
            const btn = Array.from(document.querySelectorAll('button[type="submit"], button')).find(b => btnRe.test(b.textContent || ''));
            if (!okStmt || !okPeriod || !okFolio || !okE || !okP || pws.length < 2 || !btn) {{
                return JSON.stringify({{ ok: false, reason: `Portal controls missing (stmt=${{okStmt}}, period=${{okPeriod}}, folio=${{okFolio}}, email=${{okE}}, pan=${{okP}})` }});
            }}
            if ({dry_j}) {{
                const checked = Array.from(document.querySelectorAll('input[type="radio"]:checked'))
                    .map(r => ((r.closest('mat-radio-button, .form-check, label') || r.parentElement)?.textContent || r.value || '').trim()).filter(Boolean);
                return JSON.stringify({{ ok: true, dry_run: true, checked }});
            }}
            btn.click(); return JSON.stringify({{ ok: true }});
        }})()"#,
        dry_j = if req.dry_run.unwrap_or(false) { "true" } else { "false" },
        stmt_j = serde_json::to_string(&cfg.statement_type_label).unwrap_or_default(),
        period_j = serde_json::to_string(&cfg.period_label).unwrap_or_default(),
        folio_j = serde_json::to_string(&cfg.folio_listing_label).unwrap_or_default(),
        email_sels = serde_json::to_string(&cfg.email_selectors).unwrap_or_default(),
        pan_sels = serde_json::to_string(&cfg.pan_selectors).unwrap_or_default(),
        pw_sel = serde_json::to_string(&cfg.password_selector).unwrap_or_default(),
        from_sels = serde_json::to_string(&cfg.from_date_selectors).unwrap_or_default(),
        to_sels = serde_json::to_string(&cfg.to_date_selectors).unwrap_or_default(),
        sub_re = serde_json::to_string(&cfg.submit_button_regex).unwrap_or_default(),
        email_j = serde_json::to_string(&req.email).unwrap_or_default(),
        pan_j = serde_json::to_string(&req.pan).unwrap_or_default(),
        pwd_j = serde_json::to_string(&req.pdf_password).unwrap_or_default(),
        from_j = serde_json::to_string(from_dt).unwrap_or_default(),
        to_j = serde_json::to_string(to_dt).unwrap_or_default(),
    );
    let eval_val = page.evaluate(js).await.map_err(|e| format!("Portal script error: {e}"))?;
    let parsed: serde_json::Value = serde_json::from_str(&eval_val.into_value::<String>().unwrap_or_default()).unwrap_or_default();
    if parsed["ok"] != true { return Err(parsed["reason"].as_str().unwrap_or("Form automation failed").to_string()); }
    if parsed["dry_run"] == true {
        let data_dir = std::env::var("DATA_DIR").unwrap_or_else(|_| "./data".into());
        let shot_path = std::path::PathBuf::from(data_dir).join("cams_dry_run.png");
        let _ = page.save_screenshot(
            chromiumoxide::page::ScreenshotParams::builder().full_page(true).build(),
            &shot_path,
        ).await;
        let radios = parsed["checked"].as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(" | "))
            .unwrap_or_default();
        return Ok(CamsPortalResponse {
            submitted: false,
            from_date: from_dt.to_string(),
            to_date: to_dt.to_string(),
            email: req.email.clone(),
            message: format!("DRY RUN (not submitted): Radios=[{radios}] • Screenshot saved to {}", shot_path.display()),
        });
    }
    sleep(Duration::from_secs(cfg.post_submit_wait_secs)).await;
    let body_txt = page.evaluate("document.body.innerText").await.ok().and_then(|v| v.into_value::<String>().ok()).unwrap_or_default().to_lowercase();
    if body_txt.contains("captcha") && !body_txt.contains("submitted") && !body_txt.contains("reference") {
        return Err("CAMS portal requested interactive reCAPTCHA verification; try again later or submit manually.".into());
    }
    Ok(CamsPortalResponse {
        submitted: true, from_date: from_dt.to_string(), to_date: to_dt.to_string(), email: req.email.clone(),
        message: format!("CAS request submitted ({from_dt} → {to_dt}) to {}. Check inbox in 2–3 minutes.", req.email),
    })
}
