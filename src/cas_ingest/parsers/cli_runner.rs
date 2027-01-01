use super::casparser_adapter::{ParsedCasStatement, parse_casparser_json};
use rand::{RngCore, rngs::OsRng};
use std::{fs, path::PathBuf, process::Command};
use tracing::{debug, error, info};

struct TempCasWorkspace {
    pdf_path: PathBuf,
    json_path: PathBuf,
}

impl TempCasWorkspace {
    fn create(bytes: &[u8]) -> Result<Self, String> {
        let mut rand_bytes = [0u8; 16];
        OsRng.fill_bytes(&mut rand_bytes);
        let token = hex::encode(rand_bytes);
        let dir = std::env::temp_dir();
        let pdf_path = dir.join(format!("mf_cas_{}.pdf", token));
        let json_path = dir.join(format!("mf_cas_{}.json", token));
        fs::write(&pdf_path, bytes).map_err(|e| format!("Failed writing temp CAS PDF: {e}"))?;
        Ok(Self { pdf_path, json_path })
    }
}

impl Drop for TempCasWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.pdf_path);
        let _ = fs::remove_file(&self.json_path);
    }
}

fn resolve_casparser_bin() -> String {
    let configured = crate::cas_ingest::config::CasIngestConfig::load().casparser_bin;
    if std::path::Path::new(&configured).exists() || !configured.starts_with('/') { configured } else { "casparser".to_string() }
}

pub fn parse_cas_pdf(pdf_bytes: &[u8], password: Option<&str>) -> Result<ParsedCasStatement, String> {
    let workspace = TempCasWorkspace::create(pdf_bytes)?;
    let bin = resolve_casparser_bin();
    info!(%bin, pdf_bytes = pdf_bytes.len(), has_password = password.is_some(), "Invoking casparser CLI on uploaded PDF");

    let mut cmd = Command::new(&bin);
    cmd.arg(&workspace.pdf_path).arg("-o").arg(&workspace.json_path);
    if let Some(pwd) = password.map(str::trim).filter(|p| !p.is_empty()) {
        cmd.arg("-p").arg(pwd);
    }

    let output = cmd.output().map_err(|e| format!("Failed executing casparser binary '{}': {} (set CASPARSER_BIN if installed in a custom venv)", bin, e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() { stderr.trim() } else { stdout.trim() };
        error!(status = ?output.status.code(), %detail, "casparser CLI exited with failure");
        return Err(format!("casparser failed (check PDF password): {}", detail));
    }
    debug!(json_path = ?workspace.json_path, "casparser CLI succeeded; reading output JSON");

    let raw_json = fs::read_to_string(&workspace.json_path).map_err(|e| {
        let stdout_preview: String = String::from_utf8_lossy(&output.stdout).chars().take(160).collect();
        format!("casparser did not produce output JSON file ({}): stdout={:?}", e, stdout_preview)
    })?;
    parse_casparser_json(&raw_json)
}

pub fn render_pdf_page_window(pdf_bytes: &[u8], password: Option<&str>, isin: &str, folio: &str, tx_date: &str, units: f64, amount: f64) -> Vec<(usize, Vec<u8>)> {
    let Ok(ws) = TempCasWorkspace::create(pdf_bytes) else { return Vec::new(); };
    let Some(pdf_str) = ws.pdf_path.to_str() else { return Vec::new(); };
    let cas_bin = resolve_casparser_bin();
    let py_bin = std::path::Path::new(&cas_bin).parent().map(|p| p.join("python3")).filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from("python3"));
    let (u_str, a_str) = (format!("{:.3}", units.abs()), format!("{:.2}", amount.abs()));
    let py_code = "import sys, io, datetime, struct, pypdfium2 as pdfium\npdf = pdfium.PdfDocument(sys.argv[1], password=sys.argv[2] or None)\nisin, folio, dt_iso, u_s, a_s = sys.argv[3].upper(), sys.argv[4].upper(), sys.argv[5], sys.argv[6], sys.argv[7]\ndt_vars = {dt_iso.upper()}\ntry:\n    d = datetime.date.fromisoformat(dt_iso)\n    dt_vars.update({d.strftime('%d-%b-%Y').upper(), d.strftime('%d/%m/%Y'), d.strftime('%d-%m-%Y'), d.strftime('%d %b %Y').upper()})\nexcept Exception: pass\nu_vars = {u_s, f'{float(u_s):,.3f}'}\na_vars = {a_s, f'{float(a_s):,.2f}'}\nn_pages = len(pdf)\nbest_idx, best_score, active_ctx = 0, -1, False\nfor i in range(n_pages):\n    txt = pdf[i].get_textpage().get_text_range().upper()\n    if isin and isin in txt: active_ctx = True\n    elif 'INF' in txt and isin not in txt: active_ctx = False\n    has_f = bool(folio and folio in txt)\n    has_d = any(v in txt for v in dt_vars)\n    has_u = any(v in txt for v in u_vars)\n    has_a = any(v in txt for v in a_vars)\n    tx_hits = (12 if has_d else 0) + (10 if has_u else 0) + (6 if has_a else 0) + (15 if (has_d and has_u) else 0)\n    ctx_pts = (6 if (isin and isin in txt) else (4 if active_ctx else 0)) + (3 if has_f else 0)\n    sc = tx_hits + ctx_pts if tx_hits > 0 else (ctx_pts // 3)\n    if sc > best_score and (tx_hits > 0 or (isin and isin in txt) or active_ctx):\n        best_score, best_idx = sc, i\nlo, hi = max(0, best_idx - 2), min(n_pages - 1, best_idx + 2)\nfor idx in range(lo, hi + 1):\n    bmp = pdf[idx].render(scale=1.6).to_pil()\n    buf = io.BytesIO(); bmp.save(buf, format='JPEG', quality=78)\n    raw = buf.getvalue()\n    sys.stdout.buffer.write(struct.pack('>II', idx + 1, len(raw)) + raw)";
    let out = match Command::new(&py_bin).args(["-c", py_code, pdf_str, password.unwrap_or(""), isin, folio, tx_date, &u_str, &a_str]).output() {
        Ok(o) => o,
        Err(e) => { tracing::warn!(error = %e, "Failed launching Python for CAS PDF snapshot"); return Vec::new(); }
    };
    if !out.status.success() {
        tracing::warn!(%isin, %folio, stderr = %String::from_utf8_lossy(&out.stderr).trim(), "CAS PDF page window rendering failed");
        return Vec::new();
    }
    let (mut pos, mut pages) = (0usize, Vec::new());
    while pos + 8 <= out.stdout.len() {
        let pg = u32::from_be_bytes(out.stdout[pos..pos + 4].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(out.stdout[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + len > out.stdout.len() { break; }
        if len >= 100 { pages.push((pg, out.stdout[pos..pos + len].to_vec())); }
        pos += len;
    }
    pages
}
