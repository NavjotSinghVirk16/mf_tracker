use rusqlite::{Connection, Result, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize)]
pub struct IsinLinkCandidateDto {
    pub scheme_code: i64, pub scheme_name: String, pub amc_name: String,
    pub plan: String, pub option: String, pub category: String, pub raw_category: String, pub raw_json: String,
    pub isin_growth: String, pub isin_reinv: String, pub scheme_status: String,
    pub link_status: String, pub priority: i64, pub reason: String,
    pub min_nav_date: Option<String>, pub max_nav_date: Option<String>,
    pub latest_nav: Option<f64>, pub nav_rows: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IsinAiHint {
    pub recommended_mode: String,
    pub recommended_codes: Vec<i64>,
    pub confidence: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingIsinLinkGroupDto {
    pub isin: String, pub reason: String, pub subscriber_count: usize,
    pub ai_hint: Option<IsinAiHint>, pub candidates: Vec<IsinLinkCandidateDto>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResolveIsinLinkInput {
    pub mode: String,
    pub ordered_scheme_codes: Vec<i64>,
}

pub const DETERMINISTIC_ISIN_SCHEME_SQL: &str =
    "SELECT s.scheme_code, s.amc_id, s.amc_name, s.category, s.scheme_name, s.status,
            (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code) AS max_d
     FROM schemes s LEFT JOIN scheme_isin_links l ON l.isin = ?1 AND l.scheme_code = s.scheme_code
     WHERE (s.isin_growth = ?1 OR s.isin_reinv = ?1) AND COALESCE(l.status, 'unlinked') != 'ignored'
     ORDER BY CASE WHEN l.status = 'confirmed' THEN 0 ELSE 1 END ASC,
              CASE WHEN l.status = 'confirmed' THEN l.priority ELSE 999999 END ASC,
              CASE WHEN s.isin_growth = ?1 THEN 0 ELSE 1 END ASC,
              CASE s.status WHEN 'active' THEN 0 WHEN 'reactivated' THEN 1 ELSE 2 END ASC,
              max_d DESC, s.scheme_code DESC LIMIT 1";

pub fn evaluate_isin_links_for_set(conn: &mut Connection, isins: &BTreeSet<String>) -> Result<usize> {
    if isins.is_empty() { return Ok(0); }
    let max_ratio = crate::nav_sync::config::NavSyncConfig::load().isin_stitch_max_nav_jump_ratio.max(1.05);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut flagged = 0usize;
    for raw in isins {
        let isin = raw.trim().to_uppercase();
        if isin.is_empty() { continue; }
        let decided: i64 = tx.query_row("SELECT COUNT(*) FROM scheme_isin_links WHERE isin = ?1 AND status IN ('confirmed', 'ignored')", params![isin], |r| r.get(0)).unwrap_or(0);
        if decided > 0 { continue; }
        let mut st = tx.prepare_cached(
            "SELECT s.scheme_code, s.isin_growth, s.isin_reinv, s.status,
                    (SELECT MIN(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code) AS min_d,
                    (SELECT MAX(nav_date) FROM nav_history WHERE scheme_code = s.scheme_code) AS max_d,
                    (SELECT nav FROM nav_history WHERE scheme_code = s.scheme_code ORDER BY nav_date ASC LIMIT 1) AS first_nav,
                    (SELECT nav FROM nav_history WHERE scheme_code = s.scheme_code ORDER BY nav_date DESC LIMIT 1) AS last_nav
             FROM schemes s WHERE s.isin_growth = ?1 OR s.isin_reinv = ?1
             ORDER BY min_d ASC NULLS LAST, max_d ASC NULLS LAST, s.scheme_code ASC"
        )?;
        let rows: Vec<(i64, String, String, String, Option<String>, Option<String>, Option<f64>, Option<f64>)> = st
            .query_map(params![isin], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
            .filter_map(Result::ok).collect();
        if rows.len() <= 1 {
            let _ = tx.execute("DELETE FROM scheme_isin_links WHERE isin = ?1 AND status = 'pending_review'", params![isin]);
            continue;
        }
        let all_growth = rows.iter().all(|r| r.1 == isin);
        let all_have_dates = rows.iter().all(|r| r.4.is_some() && r.5.is_some());
        let mut non_overlapping = all_growth && all_have_dates;
        let mut reason = if !all_growth { "growth_reinv_cross_list" } else if !all_have_dates { "missing_nav_bounds" } else { "overlapping_nav_dates" };
        if non_overlapping {
            for w in rows.windows(2) {
                let prev_max = w[0].5.as_deref().unwrap_or("");
                let next_min = w[1].4.as_deref().unwrap_or("");
                if prev_max >= next_min { non_overlapping = false; reason = "overlapping_nav_dates"; break; }
                if let (Some(p_nav), Some(n_nav)) = (w[0].7, w[1].6) && p_nav > 0.0 && n_nav > 0.0 {
                    let ratio = (n_nav / p_nav).max(p_nav / n_nav);
                    if ratio > max_ratio { non_overlapping = false; reason = "nav_scale_discontinuity"; break; }
                }
            }
        }
        let prev_hint: String = tx.query_row(
            "SELECT ai_hint_json FROM scheme_isin_links WHERE isin = ?1 AND status = 'pending_review' AND ai_hint_json != '' LIMIT 1",
            params![isin], |r| r.get(0),
        ).unwrap_or_default();
        let _ = tx.execute("DELETE FROM scheme_isin_links WHERE isin = ?1 AND status = 'pending_review'", params![isin]);
        if non_overlapping {
            for (idx, r) in rows.iter().rev().enumerate() {
                tx.execute(
                    "INSERT INTO scheme_isin_links (isin, scheme_code, priority, status, reason, confirmed_by, updated_at) VALUES (?1, ?2, ?3, 'confirmed', 'auto_non_overlapping_stitch', 'system', datetime('now'))",
                    params![isin, r.0, idx as i64],
                )?;
            }
        } else {
            flagged += 1;
            for (idx, r) in rows.iter().rev().enumerate() {
                tx.execute(
                    "INSERT INTO scheme_isin_links (isin, scheme_code, priority, status, reason, ai_hint_json, confirmed_by, updated_at) VALUES (?1, ?2, ?3, 'pending_review', ?4, ?5, '', datetime('now'))",
                    params![isin, r.0, idx as i64, reason, prev_hint],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(flagged)
}

pub fn list_pending_isin_links(conn: &Connection, sub_counts: &std::collections::HashMap<String, usize>) -> std::result::Result<Vec<PendingIsinLinkGroupDto>, String> {
    let mut st = conn.prepare(
        "WITH pending AS (
            SELECT isin, scheme_code, status, priority, reason, ai_hint_json
            FROM scheme_isin_links WHERE status = 'pending_review'
         ), stats AS (
            SELECT h.scheme_code, MIN(h.nav_date) AS min_d, MAX(h.nav_date) AS max_d, COUNT(*) AS cnt
            FROM nav_history h WHERE h.scheme_code IN (SELECT scheme_code FROM pending) GROUP BY h.scheme_code
         )
         SELECT p.isin, s.scheme_code, s.scheme_name, s.amc_name, s.plan, s.option, s.category, s.raw_category, s.raw_json,
                s.isin_growth, s.isin_reinv, s.status, p.status, p.priority, p.reason, p.ai_hint_json,
                st.min_d, st.max_d,
                (SELECT nav FROM nav_history WHERE scheme_code = s.scheme_code AND nav_date = st.max_d LIMIT 1),
                COALESCE(st.cnt, 0)
         FROM pending p JOIN schemes s ON s.scheme_code = p.scheme_code LEFT JOIN stats st ON st.scheme_code = s.scheme_code
         ORDER BY p.isin ASC, p.priority ASC, s.scheme_code DESC"
    ).map_err(|e| e.to_string())?;
    let mut grouped: std::collections::BTreeMap<String, (String, String, Vec<IsinLinkCandidateDto>)> = std::collections::BTreeMap::new();
    let rows = st.query_map([], |r| {
        let isin: String = r.get(0)?;
        let h: String = r.get(15)?;
        let cand = IsinLinkCandidateDto {
            scheme_code: r.get(1)?, scheme_name: r.get(2)?, amc_name: r.get(3)?, plan: r.get(4)?, option: r.get(5)?,
            category: r.get(6)?, raw_category: r.get(7)?, raw_json: r.get(8)?, isin_growth: r.get(9)?,
            isin_reinv: r.get(10)?, scheme_status: r.get(11)?, link_status: r.get(12)?, priority: r.get(13)?,
            reason: r.get(14)?, min_nav_date: r.get(16)?, max_nav_date: r.get(17)?, latest_nav: r.get(18)?, nav_rows: r.get(19)?,
        };
        Ok((isin, h, cand))
    }).map_err(|e| e.to_string())?;
    for (isin, h, cand) in rows.flatten() {
        let entry = grouped.entry(isin).or_insert_with(|| (cand.reason.clone(), String::new(), Vec::new()));
        if !h.trim().is_empty() && entry.1.is_empty() { entry.1 = h; }
        entry.2.push(cand);
    }
    let mut out: Vec<PendingIsinLinkGroupDto> = grouped.into_iter().map(|(isin, (reason, raw_hint, candidates))| {
        let subscriber_count = *sub_counts.get(&isin).unwrap_or(&0);
        let ai_hint = serde_json::from_str::<IsinAiHint>(&raw_hint).ok();
        PendingIsinLinkGroupDto { isin, reason, subscriber_count, ai_hint, candidates }
    }).collect();
    out.sort_by(|a, b| b.subscriber_count.cmp(&a.subscriber_count).then_with(|| a.isin.cmp(&b.isin)));
    Ok(out)
}

pub fn resolve_isin_link(conn: &mut Connection, isin_raw: &str, inp: &ResolveIsinLinkInput, admin_id: &str) -> std::result::Result<(), String> {
    let isin = isin_raw.trim().to_uppercase();
    if isin.is_empty() || inp.ordered_scheme_codes.is_empty() {
        return Err("Select at least one scheme code to confirm.".into());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let mut all_st = tx.prepare("SELECT scheme_code FROM schemes WHERE isin_growth = ?1 OR isin_reinv = ?1").map_err(|e| e.to_string())?;
    let valid_codes: Vec<i64> = all_st.query_map(params![isin], |r| r.get(0)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    drop(all_st);
    if valid_codes.is_empty() { return Err(format!("No schemes found for ISIN '{isin}'")); }
    for &c in &inp.ordered_scheme_codes {
        if !valid_codes.contains(&c) { return Err(format!("Scheme code {c} does not belong to ISIN '{isin}'")); }
    }
    let chosen: Vec<i64> = if inp.mode.trim().eq_ignore_ascii_case("single") { vec![inp.ordered_scheme_codes[0]] } else { inp.ordered_scheme_codes.clone() };
    let _ = tx.execute("DELETE FROM scheme_isin_links WHERE isin = ?1", params![isin]);
    for (idx, &code) in chosen.iter().enumerate() {
        tx.execute("INSERT INTO scheme_isin_links (isin, scheme_code, priority, status, reason, confirmed_by, updated_at) VALUES (?1, ?2, ?3, 'confirmed', 'admin_confirmed', ?4, datetime('now'))", params![isin, code, idx as i64, admin_id]).map_err(|e| e.to_string())?;
    }
    for code in valid_codes {
        if !chosen.contains(&code) {
            tx.execute("INSERT INTO scheme_isin_links (isin, scheme_code, priority, status, reason, confirmed_by, updated_at) VALUES (?1, ?2, 999999, 'ignored', 'admin_ignored', ?3, datetime('now'))", params![isin, code, admin_id]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())
}

pub fn save_isin_ai_hints(conn: &mut Connection, hints: &std::collections::HashMap<String, IsinAiHint>) -> std::result::Result<usize, String> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
    let mut saved = 0usize;
    for (raw_isin, hint) in hints {
        let isin = raw_isin.trim().to_uppercase();
        if let Ok(json_str) = serde_json::to_string(hint) {
            let n = tx.execute("UPDATE scheme_isin_links SET ai_hint_json = ?1, updated_at = datetime('now') WHERE isin = ?2 AND status = 'pending_review'", params![json_str, isin]).map_err(|e| e.to_string())?;
            if n > 0 { saved += 1; }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(saved)
}

pub fn approve_high_confidence_isin_links(conn: &mut Connection, confirmed_by: &str) -> std::result::Result<usize, String> {
    let rows: Vec<(String, String)> = {
        let mut st = conn.prepare("SELECT DISTINCT isin, ai_hint_json FROM scheme_isin_links WHERE status = 'pending_review' AND ai_hint_json != ''").map_err(|e| e.to_string())?;
        let mapped = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        mapped.filter_map(Result::ok).collect()
    };
    let mut approved = 0usize;
    for (isin, raw_hint) in rows {
        let Ok(hint) = serde_json::from_str::<IsinAiHint>(&raw_hint) else { continue; };
        if !hint.confidence.trim().eq_ignore_ascii_case("high") || hint.recommended_codes.is_empty() { continue; }
        let mode = if hint.recommended_mode.trim().eq_ignore_ascii_case("stitch") { "stitch".to_string() } else { "single".to_string() };
        let inp = ResolveIsinLinkInput { mode, ordered_scheme_codes: hint.recommended_codes };
        if resolve_isin_link(conn, &isin, &inp, confirmed_by).is_ok() {
            approved += 1;
        }
    }
    Ok(approved)
}
