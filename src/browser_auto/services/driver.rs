use crate::browser_auto::config::BrowserAutoConfig;
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::browser::BrowserContextId;
use chromiumoxide::cdp::browser_protocol::target::{CreateBrowserContextParams, CreateTargetParams};
use chromiumoxide::Page;
use futures_util::StreamExt;
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserMode { None, Container, Host, Bundled }

impl BrowserMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_lowercase().as_str() {
            "" | "none" | "disabled" | "off" => Ok(Self::None),
            "container" => Ok(Self::Container),
            "host" => Ok(Self::Host),
            "bundled" | "local" => Ok(Self::Bundled),
            other => Err(format!("Unsupported BROWSER_MODE '{other}'")),
        }
    }
}

pub struct ManagedBrowserSession {
    browser: Browser,
    context_id: Option<BrowserContextId>,
    owns_process: bool,
    handler_task: JoinHandle<()>,
}

impl ManagedBrowserSession {
    pub async fn open(cfg: &BrowserAutoConfig) -> Result<(Self, Page), String> {
        match BrowserMode::parse(&cfg.mode)? {
            BrowserMode::None => Err("Browser automation is disabled (BROWSER_MODE=none)".into()),
            BrowserMode::Bundled => Self::open_bundled(cfg).await,
            BrowserMode::Container | BrowserMode::Host => Self::open_remote_cdp(cfg).await,
        }
    }
    async fn open_bundled(cfg: &BrowserAutoConfig) -> Result<(Self, Page), String> {
        if !std::path::Path::new(&cfg.chromium_bin).exists() {
            return Err(format!("Chromium not found at '{}'. Rebuild with INSTALL_CHROMIUM=true.", cfg.chromium_bin));
        }
        let mut builder = BrowserConfig::builder()
            .chrome_executable(&cfg.chromium_bin)
            .no_sandbox()
            .window_size(cfg.window_width, cfg.window_height);
        for arg in &cfg.chromium_args {
            if !arg.trim().is_empty() { builder = builder.arg(arg.trim()); }
        }
        let b_cfg = builder.build().map_err(|e| format!("Chromium config error: {e}"))?;
        let (browser, mut handler) = Browser::launch(b_cfg).await.map_err(|e| format!("Chromium launch failed: {e}"))?;
        let handler_task = tokio::spawn(async move { while handler.next().await.is_some() {} });
        let page = browser.new_page("about:blank").await.map_err(|e| format!("New page failed: {e}"))?;
        Ok((Self { browser, context_id: None, owns_process: true, handler_task }, page))
    }

    async fn open_remote_cdp(cfg: &BrowserAutoConfig) -> Result<(Self, Page), String> {
        let ws_url = resolve_cdp_ws_endpoint(&cfg.cdp_url, cfg.cdp_connect_timeout_secs).await?;
        let (browser, mut handler) = Browser::connect(&ws_url).await.map_err(|e| format!("CDP connect failed ({ws_url}): {e}"))?;
        let handler_task = tokio::spawn(async move { while handler.next().await.is_some() {} });
        let ctx_id = browser.create_browser_context(CreateBrowserContextParams::default()).await.map_err(|e| format!("Context error: {e}"))?;
        let page = browser.new_page(CreateTargetParams { url: "about:blank".into(), browser_context_id: Some(ctx_id.clone()), ..Default::default() })
            .await.map_err(|e| format!("Tab creation failed: {e}"))?;
        Ok((Self { browser, context_id: Some(ctx_id), owns_process: false, handler_task }, page))
    }

    pub async fn close(mut self) {
        if let Some(ctx_id) = self.context_id.take() {
            let _ = self.browser.dispose_browser_context(ctx_id).await;
        }
        if self.owns_process { let _ = self.browser.close().await; }
        self.handler_task.abort();
    }
}

pub async fn resolve_cdp_ws_endpoint(base_url: &str, timeout_secs: u64) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") { return Ok(trimmed.to_string()); }
    let ver_url = format!("{trimmed}/json/version");
    let resp = reqwest::Client::builder().timeout(std::time::Duration::from_secs(timeout_secs.max(1))).build().map_err(|e| e.to_string())?
        .get(&ver_url).send().await.map_err(|e| format!("Cannot reach CDP at {ver_url}: {e}"))?;
    let json: serde_json::Value = resp.json().await.map_err(|e| format!("Invalid CDP JSON: {e}"))?;
    json["webSocketDebuggerUrl"].as_str().map(str::to_string).ok_or_else(|| "Missing webSocketDebuggerUrl".into())
}
