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

pub fn extract_installment_marker(description: &str) -> String {
    let lower = description.to_ascii_lowercase();
    for pat in ["systematic investment", "installment", "inst no", "inst.", "inst ", "tranche", "sip"] {
        if let Some(idx) = lower.find(pat) {
            let rest = lower[idx + pat.len()..].trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
            let mut nums = Vec::new();
            let mut cur = String::new();
            for ch in rest.chars().take(24) {
                if ch.is_ascii_digit() {
                    cur.push(ch);
                } else if !cur.is_empty() {
                    nums.push(std::mem::take(&mut cur));
                    if nums.len() == 2 { break; }
                }
            }
            if !cur.is_empty() && nums.len() < 2 { nums.push(cur); }
            if nums.len() == 2 && (rest.contains('/') || rest.contains(" of ")) {
                return format!("{}/{}", nums[0], nums[1]);
            }
            if let Some(first) = nums.first() {
                return first.clone();
            }
        }
    }
    String::new()
}

pub fn compute_canonical_tx_fingerprint(
    folio: &str,
    isin: &str,
    tx_date: &str,
    tx_type: &str,
    units: f64,
    raw_amount: f64,
    installment_marker: &str,
    occurrence: usize,
) -> String {
    let canonical = format!(
        "{}|{}|{}|{}|{:.4}|{:.2}|{}#{}",
        folio.trim().to_uppercase(),
        isin.trim().to_uppercase(),
        tx_date.trim(),
        tx_type.trim().to_uppercase(),
        units,
        raw_amount,
        installment_marker.trim().to_uppercase(),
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

pub fn utc_db_to_iso(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if chrono::DateTime::parse_from_rfc3339(s).is_ok() {
        return s.to_string();
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
    {
        return chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(ndt, chrono::Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    }
    s.to_string()
}

pub fn market_date_to_iso(ymd: &str) -> String {
    use chrono::TimeZone;
    let s = ymd.trim();
    if s.is_empty() {
        return String::new();
    }
    if chrono::DateTime::parse_from_rfc3339(s).is_ok() {
        return s.to_string();
    }
    let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") else {
        return s.to_string();
    };
    let tz = configured_tz();
    let ndt = d.and_hms_opt(23, 59, 0).unwrap_or_else(|| d.and_hms_opt(12, 0, 0).unwrap());
    match tz.from_local_datetime(&ndt).single().or_else(|| tz.from_local_datetime(&ndt).earliest()) {
        Some(dt) => dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        None => s.to_string(),
    }
}
