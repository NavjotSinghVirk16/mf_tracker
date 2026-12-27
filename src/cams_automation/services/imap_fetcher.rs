use crate::cams_automation::config::CamsAutoConfig;
use async_imap::Session;
use futures_util::TryStreamExt;
use mailparse::{parse_mail, DispositionType, ParsedMail};
use rustls_pki_types::ServerName;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::client::TlsStream;
use tokio_rustls::{rustls, TlsConnector};

use super::forwarder::ForwardUploadResult;

#[derive(Debug, Clone, serde::Serialize)]
pub struct FetchedPdfMeta {
    pub uid: u32,
    pub filename: String,
    pub size_bytes: usize,
    pub forwarded: bool,
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ImapSyncReport {
    pub emails_matched: usize,
    pub pdfs_processed: usize,
    pub total_parsed: usize,
    pub inserted_count: usize,
    pub skipped_duplicates: usize,
    pub items: Vec<FetchedPdfMeta>,
    pub errors: Vec<String>,
}

pub async fn fetch_and_process<F, Fut>(
    cfg: &CamsAutoConfig,
    mut handler: F,
) -> Result<ImapSyncReport, String>
where
    F: FnMut(String, Vec<u8>) -> Fut,
    Fut: Future<Output = Result<ForwardUploadResult, String>>,
{
    if cfg.imap_username.is_empty() || cfg.imap_app_password.is_empty() {
        return Err("IMAP Email / Username or IMAP App Password is missing.".to_string());
    }

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol config failed: {e}"))?
        .with_root_certificates(root_store)
        .with_no_client_auth();

    tracing::info!(host = %cfg.imap_host, port = cfg.imap_port, user = %cfg.imap_username, mailbox = %cfg.imap_mailbox, "Connecting to IMAP server");
    let io_wait = Duration::from_secs(cfg.imap_timeout_secs.max(5));
    let connector = TlsConnector::from(Arc::new(tls_config));
    let tcp = timeout(io_wait, TcpStream::connect((cfg.imap_host.as_str(), cfg.imap_port)))
        .await
        .map_err(|_| format!("IMAP TCP connect timed out after {}s", io_wait.as_secs()))?
        .map_err(|e| format!("IMAP TCP connect failed: {e}"))?;

    let server_name = ServerName::try_from(cfg.imap_host.clone())
        .map_err(|e| format!("Invalid IMAP server hostname: {e}"))?;

    let tls_stream: TlsStream<TcpStream> = timeout(io_wait, connector.connect(server_name, tcp))
        .await
        .map_err(|_| format!("IMAP TLS handshake timed out after {}s", io_wait.as_secs()))?
        .map_err(|e| format!("IMAP TLS handshake failed: {e}"))?;

    let client = async_imap::Client::new(tls_stream);
    let mut session: Session<TlsStream<TcpStream>> = timeout(
        io_wait,
        client.login(&cfg.imap_username, &cfg.imap_app_password),
    )
    .await
    .map_err(|_| format!("IMAP login timed out after {}s", io_wait.as_secs()))?
    .map_err(|(e, _)| format!("IMAP login failed: {e}"))?;

    session
        .select(&cfg.imap_mailbox)
        .await
        .map_err(|e| format!("Failed selecting mailbox '{}': {e}", cfg.imap_mailbox))?;

    let mut query_parts = Vec::new();
    let sender_clean = cfg.sender_filter.trim().replace('"', "");
    if !sender_clean.is_empty() {
        query_parts.push(format!("FROM \"{sender_clean}\""));
    }
    if cfg.unseen_only {
        query_parts.push("UNSEEN".to_string());
    }
    if let Some(subj) = &cfg.subject_filter {
        query_parts.push(format!("SUBJECT \"{}\"", subj.replace('"', "")));
    }
    let search_query = if query_parts.is_empty() { "ALL".to_string() } else { query_parts.join(" ") };

    let raw_uids = session
        .uid_search(&search_query)
        .await
        .map_err(|e| format!("IMAP UID search failed: {e}"))?;

    let mut uids: Vec<u32> = raw_uids.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    if cfg.max_emails_to_fetch > 0 && uids.len() > cfg.max_emails_to_fetch {
        uids.truncate(cfg.max_emails_to_fetch);
    }

    let mut report = ImapSyncReport {
        emails_matched: uids.len(),
        pdfs_processed: 0,
        total_parsed: 0,
        inserted_count: 0,
        skipped_duplicates: 0,
        items: Vec::new(),
        errors: Vec::new(),
    };

    for uid in uids {
        let uid_str = uid.to_string();
        let messages_stream = session
            .uid_fetch(&uid_str, "BODY.PEEK[]")
            .await
            .map_err(|e| format!("Failed fetching UID {uid}: {e}"))?;

        let messages: Vec<_> = messages_stream
            .try_collect()
            .await
            .map_err(|e| format!("Failed reading message stream for UID {uid}: {e}"))?;

        let Some(msg) = messages.first() else { continue };
        let Some(raw_body) = msg.body() else { continue };

        let parsed = match parse_mail(raw_body) {
            Ok(p) => p,
            Err(e) => {
                report.errors.push(format!("UID {uid} MIME parse error: {e}"));
                continue;
            }
        };

        let Some((filename, pdf_bytes)) = extract_pdf_attachment(&parsed, &cfg.default_attachment_name) else {
            continue;
        };

        let size_bytes = pdf_bytes.len();

        match handler(filename.clone(), pdf_bytes).await {
            Ok(stats) => {
                if !cfg.dry_run_no_mark_seen {
                    if let Ok(store_stream) =
                        session.uid_store(&uid_str, "+FLAGS (\\Seen)").await
                    {
                        let _ = store_stream.try_collect::<Vec<_>>().await;
                    }
                }
                report.pdfs_processed += 1;
                report.total_parsed += stats.total_parsed;
                report.inserted_count += stats.inserted_count;
                report.skipped_duplicates += stats.skipped_duplicates;
                report.items.push(FetchedPdfMeta {
                    uid,
                    filename,
                    size_bytes,
                    forwarded: true,
                    total_parsed: stats.total_parsed,
                    inserted_count: stats.inserted_count,
                    skipped_duplicates: stats.skipped_duplicates,
                });
            }
            Err(err) => {
                report
                    .errors
                    .push(format!("UID {uid} ({filename}) failed: {err}"));
            }
        }
    }

    let _ = session.logout().await;
    Ok(report)
}

fn extract_pdf_attachment(mail: &ParsedMail, default_name: &str) -> Option<(String, Vec<u8>)> {
    let disp = mail.get_content_disposition();
    if disp.disposition == DispositionType::Attachment {
        let filename = disp
            .params
            .get("filename")
            .cloned()
            .unwrap_or_else(|| default_name.to_string());

        if filename.to_lowercase().ends_with(".pdf") || mail.ctype.mimetype == "application/pdf" {
            if let Ok(bytes) = mail.get_body_raw() {
                return Some((filename, bytes));
            }
        }
    }

    for sub in &mail.subparts {
        if let Some(found) = extract_pdf_attachment(sub, default_name) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_pdf_attachment_from_multipart_email() {
        let raw_eml = concat!(
            "From: donotreply@camsonline.com\r\n",
            "Subject: Consolidated Account Statement\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"BOUNDARY123\"\r\n\r\n",
            "--BOUNDARY123\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n\r\n",
            "Dear Investor, please find your CAS attached.\r\n",
            "--BOUNDARY123\r\n",
            "Content-Type: application/pdf; name=\"CAMS_CAS_Dec2026.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"CAMS_CAS_Dec2026.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n\r\n",
            "JVBERi0xLjQKJSBkdW1teSBwZGYK\r\n",
            "--BOUNDARY123--\r\n"
        );

        let parsed = parse_mail(raw_eml.as_bytes()).expect("Failed parsing sample EML");
        let (fname, bytes) =
            extract_pdf_attachment(&parsed, "cams_cas.pdf").expect("Failed extracting PDF attachment");

        assert_eq!(fname, "CAMS_CAS_Dec2026.pdf");
        assert!(bytes.starts_with(b"%PDF-1.4"));
    }
}
