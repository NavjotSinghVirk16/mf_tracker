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

pub fn render_pdf_page_snapshot(pdf_bytes: &[u8], password: Option<&str>, isin: &str, folio: &str, tx_date: &str) -> Option<(usize, Vec<u8>)> {
    let ws = TempCasWorkspace::create(pdf_bytes).ok()?;
    let cas_bin = resolve_casparser_bin();
    let py_bin = std::path::Path::new(&cas_bin).parent().map(|p| p.join("python3")).filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from("python3"));
    let py_code = "import sys, io, pypdfium2 as pdfium\npdf = pdfium.PdfDocument(sys.argv[1], password=sys.argv[2] or None)\nisin, folio, dt = sys.argv[3].upper(), sys.argv[4], sys.argv[5]\nmatch_idx = 0\nfor i in range(len(pdf)):\n    txt = pdf[i].get_textpage().get_text_range().upper()\n    if isin in txt and (not folio or folio.upper() in txt):\n        match_idx = i\n        if dt in txt: break\nbmp = pdf[match_idx].render(scale=1.6).to_pil()\nbuf = io.BytesIO(); bmp.save(buf, format='JPEG', quality=78)\nsys.stdout.write(f'{match_idx+1}\\n'); sys.stdout.flush(); sys.stdout.buffer.write(buf.getvalue())";
    let out = match Command::new(&py_bin).args(["-c", py_code, ws.pdf_path.to_str()?, password.unwrap_or(""), isin, folio, tx_date]).output() {
        Ok(o) => o,
        Err(e) => { tracing::warn!(error = %e, "Failed launching Python for CAS PDF snapshot"); return None; }
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        tracing::warn!(%isin, %folio, stderr = %stderr.trim(), "CAS PDF page snapshot rendering failed");
        return None;
    }
    let nl = out.stdout.iter().position(|&b| b == b'\n')?;
    let page_no = std::str::from_utf8(&out.stdout[..nl]).ok()?.trim().parse::<usize>().ok()?;
    let img = out.stdout[nl + 1..].to_vec();
    if img.len() < 100 { None } else { Some((page_no, img)) }
}
