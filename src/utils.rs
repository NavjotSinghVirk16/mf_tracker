use sha2::{Digest, Sha256};

pub const DEFAULT_REVERSAL_KEYWORDS: &[&str] = &[
    "reversal", "reversed", "bounced", "dishonour", "rejected",
    "credit not received", "payment not received", "not realised",
    "not realized", "insufficient fund", "ecs return", "nach return",
];

pub fn default_reversal_keywords() -> Vec<String> {
    DEFAULT_REVERSAL_KEYWORDS.iter().map(|s| (*s).to_string()).collect()
}

pub fn is_reversal_description(tx_type: &str, description: &str) -> bool {
    let t = tx_type.trim().to_ascii_lowercase();
    if t == "reversal" {
        return true;
    }
    let d = description.trim().to_ascii_lowercase();
    let kws = crate::portfolio::config::PortfolioConfig::load().reversal_keywords;
    kws.iter().any(|kw| !kw.trim().is_empty() && d.contains(&kw.trim().to_ascii_lowercase()))
}

pub fn compute_canonical_tx_fingerprint(
    folio: &str,
    isin: &str,
    tx_date: &str,
    tx_type: &str,
    units: f64,
    gross_amount: f64,
    stamp_duty: f64,
    stt: f64,
    occurrence: usize,
) -> String {
    let canonical = format!(
        "{}|{}|{}|{}|{:.4}|{:.2}|{:.2}|{:.2}#{}",
        folio.trim().to_uppercase(),
        isin.trim().to_uppercase(),
        tx_date.trim(),
        tx_type.trim().to_uppercase(),
        units,
        gross_amount,
        stamp_duty,
        stt,
        occurrence
    );
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

#[inline]
pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[inline]
pub fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

pub fn compute_amc_id(amc_name: &str) -> i64 {
    let norm = amc_name
        .split_whitespace()
        .collect::<Vec<&str>>()
        .join(" ")
        .to_ascii_lowercase();
    if norm.is_empty() {
        return 0;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in norm.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let masked = (hash & 0x7FFF_FFFF_FFFF_FFFF) as i64;
    if masked == 0 { 1 } else { masked }
}

pub fn configured_tz() -> chrono_tz::Tz {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let raw = std::env::var("TZ").unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return chrono_tz::Asia::Kolkata;
    }
    match trimmed.parse::<chrono_tz::Tz>() {
        Ok(tz) => tz,
        Err(_) => {
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!(tz = %trimmed, "Invalid TZ environment variable; falling back to Asia/Kolkata");
            }
            chrono_tz::Asia::Kolkata
        }
    }
}

pub fn now_configured_tz() -> chrono::DateTime<chrono_tz::Tz> {
    chrono::Utc::now().with_timezone(&configured_tz())
}

pub fn today_configured_tz() -> chrono::NaiveDate {
    now_configured_tz().date_naive()
}
