use sha2::{Digest, Sha256};

const REVERSAL_KEYWORDS: &[&str] = &[
    "reversal", "reversed", "bounced", "dishonour", "rejected",
    "credit not received", "payment not received", "not realised",
    "not realized", "insufficient fund", "ecs return", "nach return",
];

pub fn is_reversal_description(tx_type: &str, description: &str) -> bool {
    let t = tx_type.trim().to_ascii_lowercase();
    if t == "reversal" {
        return true;
    }
    let d = description.trim().to_ascii_lowercase();
    REVERSAL_KEYWORDS.iter().any(|kw| d.contains(kw))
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
