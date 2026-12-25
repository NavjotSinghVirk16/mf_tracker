use crate::nav_sync::repository::nav_repo::{NavRecord, SchemeRecord};
use chrono::NaiveDate;

#[derive(Debug, Clone, Default)]
struct ColumnMap {
    headers: Vec<String>,
    scheme_code: Option<usize>, scheme_name: Option<usize>,
    isin_growth: Option<usize>, isin_reinv: Option<usize>,
    plan: Option<usize>, option: Option<usize>,
    nav: Option<usize>, repurchase_price: Option<usize>, sale_price: Option<usize>, date: Option<usize>,
}

impl ColumnMap {
    fn from_header(header_line: &str) -> Self {
        let mut map = Self::default();
        for (idx, raw_col) in header_line.split(';').enumerate() {
            let trimmed = raw_col.trim();
            map.headers.push(trimmed.to_string());
            let h = trimmed.to_lowercase();
            if h.contains("scheme code") { map.scheme_code = Some(idx); }
            else if h.contains("scheme name") { map.scheme_name = Some(idx); }
            else if h.contains("isin") {
                if map.isin_growth.is_none() { map.isin_growth = Some(idx); }
                else if map.isin_reinv.is_none() { map.isin_reinv = Some(idx); }
            } else if h == "plan" || h.contains("plan name") { map.plan = Some(idx); }
            else if h == "option" || h.contains("option name") { map.option = Some(idx); }
            else if h.contains("net asset value") || h == "nav" { map.nav = Some(idx); }
            else if h.contains("repurchase price") || h == "repurchase" { map.repurchase_price = Some(idx); }
            else if h.contains("sale price") || h == "sale" { map.sale_price = Some(idx); }
            else if h == "date" || h.contains("nav date") { map.date = Some(idx); }
        }
        map
    }
    fn is_valid(&self) -> bool { self.scheme_code.is_some() && self.scheme_name.is_some() && self.nav.is_some() && self.date.is_some() }
    fn fallback_default() -> Self {
        Self::from_header("Scheme Code;ISIN Div Payout/ ISIN Growth;ISIN Div Reinvestment;Scheme Name;Plan;Option;Net Asset Value;Date")
    }
    #[inline]
    fn get<'a>(cols: &'a [&'a str], idx: Option<usize>) -> &'a str { idx.and_then(|i| cols.get(i)).map(|s| s.trim()).unwrap_or("") }
}
impl ColumnMap {
    fn row_to_json(&self, cols: &[&str], amc_name: &str, raw_category: &str) -> String {
        let mut json = String::from("{");
        let mut first = true;
        for (idx, val) in cols.iter().enumerate() {
            let key = self.headers.get(idx).filter(|k| !k.is_empty()).map(|k| k.as_str()).unwrap_or("unknown_col");
            if !first { json.push(','); }
            first = false;
            json.push('"'); escape_json_str(key, &mut json); json.push_str("\":\""); escape_json_str(val.trim(), &mut json); json.push('"');
        }
        if !amc_name.is_empty() { if !first { json.push(','); } first = false; json.push_str(r#""AMC":""#); escape_json_str(amc_name, &mut json); json.push('"'); }
        if !raw_category.is_empty() { if !first { json.push(','); } json.push_str(r#""Category":""#); escape_json_str(raw_category, &mut json); json.push('"'); }
        json.push('}');
        json
    }
}

fn escape_json_str(input: &str, out: &mut String) {
    for ch in input.chars() {
        match ch {
            '"' => out.push_str(r#"\""#), '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#), '\r' => out.push_str(r#"\r"#), '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

pub fn parse_amfi_text(raw_text: &str) -> (Vec<SchemeRecord>, Vec<NavRecord>) {
    let ceiling = super::coordinator::SyncCoordinator::today_ist() + chrono::Duration::days(1);
    parse_amfi_text_with_ceiling(raw_text, ceiling).unwrap_or_else(|_| (Vec::new(), Vec::new()))
}
pub fn parse_amfi_text_with_ceiling(raw_text: &str, max_date: NaiveDate) -> Result<(Vec<SchemeRecord>, Vec<NavRecord>), String> {
    let (mut schemes, mut navs) = (Vec::new(), Vec::new());
    let (mut current_raw_cat, mut current_cat, mut current_amc) = (String::new(), "Other".to_string(), String::new());
    let mut col_map: Option<ColumnMap> = None;
    let date_ceiling = max_date + chrono::Duration::days(1);

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        if trimmed.contains(';') {
            let lower = trimmed.to_lowercase();
            if lower.contains("scheme code") && (lower.contains("net asset value") || lower.split(';').any(|c| c.trim() == "nav")) {
                let parsed = ColumnMap::from_header(trimmed);
                if parsed.is_valid() { col_map = Some(parsed); }
                continue;
            }
        }
        if !trimmed.contains(';') {
            if trimmed.starts_with("Open Ended") || trimmed.starts_with("Close Ended") || trimmed.starts_with("Interval") {
                current_raw_cat = trimmed.to_string();
                current_cat = simplify_category(trimmed);
            } else if !trimmed.starts_with('<') { current_amc = trimmed.to_string(); }
            continue;
        }
        let active_map = col_map.get_or_insert_with(ColumnMap::fallback_default);
        let cols: Vec<&str> = trimmed.split(';').collect();
        let Ok(scheme_code) = ColumnMap::get(&cols, active_map.scheme_code).parse::<i64>() else { continue };
        let Ok(nav) = ColumnMap::get(&cols, active_map.nav).parse::<f64>() else { continue };
        let scheme_name = ColumnMap::get(&cols, active_map.scheme_name);
        if !nav.is_finite() || nav <= 0.0 || scheme_name.is_empty() { continue; }
        let Ok(parsed_date) = NaiveDate::parse_from_str(ColumnMap::get(&cols, active_map.date), "%d-%b-%Y") else { continue };
        if parsed_date > date_ceiling { continue; }
        let iso_date = parsed_date.format("%Y-%m-%d").to_string();
        let rep = parse_optional_price(ColumnMap::get(&cols, active_map.repurchase_price));
        let sale = parse_optional_price(ColumnMap::get(&cols, active_map.sale_price));
        let raw_json = active_map.row_to_json(&cols, &current_amc, &current_raw_cat);
        schemes.push((scheme_code, clean_placeholder(ColumnMap::get(&cols, active_map.isin_growth)), clean_placeholder(ColumnMap::get(&cols, active_map.isin_reinv)), scheme_name.to_string(), clean_placeholder(ColumnMap::get(&cols, active_map.plan)), clean_placeholder(ColumnMap::get(&cols, active_map.option)), current_amc.clone(), current_cat.clone(), current_raw_cat.clone(), raw_json));
        navs.push((scheme_code, iso_date, nav, rep, sale));
    }
    Ok((schemes, navs))
}
fn parse_optional_price(raw: &str) -> Option<f64> {
    let c = clean_placeholder(raw);
    if c.is_empty() { None } else { c.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0) }
}

fn simplify_category(header: &str) -> String {
    let h = header.to_lowercase();
    if h.contains("equity") || h.contains("elss") || h.contains("index") || h.contains("etf") { "Equity".into() }
    else if h.contains("debt") || h.contains("liquid") || h.contains("gilt") || h.contains("money market") || h.contains("overnight") { "Debt".into() }
    else if h.contains("hybrid") || h.contains("balanced") || h.contains("arbitrage") { "Hybrid".into() }
    else { "Other".into() }
}

fn clean_placeholder(raw: &str) -> String {
    let t = raw.trim();
    if t == "-" || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("n.a.") { String::new() } else { t.to_string() }
}
