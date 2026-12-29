use serde::Deserialize;
use serde::de::{self, Visitor};
use std::fmt;

pub(super) fn de_opt_f64<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where D: de::Deserializer<'de> {
    struct OptF64Visitor;
    impl<'de> Visitor<'de> for OptF64Visitor {
        type Value = Option<f64>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("a number, numeric string, or null") }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> { Ok(if v.is_finite() { Some(v) } else { None }) }
        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> { Ok(Some(v as f64)) }
        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> { Ok(Some(v as f64)) }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> where E: de::Error {
            let trimmed = v.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed == "-" { return Ok(None); }
            let is_neg = trimmed.starts_with('(') && trimmed.ends_with(')');
            let cleaned = trimmed.trim_start_matches('(').trim_end_matches(')').replace(',', "");
            if cleaned.is_empty() { return Ok(None); }
            cleaned.parse::<f64>().map(|val| if !val.is_finite() { None } else if is_neg { Some(-val) } else { Some(val) }).map_err(de::Error::custom)
        }
    }
    deserializer.deserialize_any(OptF64Visitor)
}

pub(super) fn de_string_or_null<'de, D>(deserializer: D) -> Result<String, D::Error>
where D: de::Deserializer<'de> {
    struct StringOrNullVisitor;
    impl<'de> Visitor<'de> for StringOrNullVisitor {
        type Value = String;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("a string or null") }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(String::new()) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(String::new()) }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> { Ok(v.to_string()) }
        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> { Ok(v) }
        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> { Ok(v.to_string()) }
        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> { Ok(v.to_string()) }
        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> { Ok(v.to_string()) }
    }
    deserializer.deserialize_any(StringOrNullVisitor)
}

#[derive(Debug, Deserialize)]
pub(super) struct CasJsonRoot {
    #[serde(default)] pub statement_period: StatementPeriodJson,
    #[serde(default)] pub investor_info: InvestorInfoJson,
    #[serde(default)] pub folios: Vec<FolioJson>,
    #[serde(default)] pub parse_warnings: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct StatementPeriodJson {
    #[serde(default, deserialize_with = "de_string_or_null")] pub from: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub to: String,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct InvestorInfoJson {
    #[serde(default, deserialize_with = "de_string_or_null")] pub name: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub email: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct FolioJson {
    #[serde(default, deserialize_with = "de_string_or_null")] pub folio: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub amc: String,
    #[serde(rename = "PAN", default, deserialize_with = "de_string_or_null")] pub pan: String,
    #[serde(rename = "KYC", default, deserialize_with = "de_string_or_null")] pub kyc: String,
    #[serde(rename = "PANKYC", default, deserialize_with = "de_string_or_null")] pub pan_kyc: String,
    #[serde(default)] pub schemes: Vec<SchemeJson>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ValuationJson {
    #[serde(default, deserialize_with = "de_opt_f64")] pub cost: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub(super) struct SchemeJson {
    #[serde(default, deserialize_with = "de_string_or_null")] pub scheme: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub isin: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub amfi: String,
    #[serde(rename = "type", default, deserialize_with = "de_string_or_null")] pub scheme_type: String,
    #[serde(default, deserialize_with = "de_opt_f64")] pub open: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")] pub close: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")] pub close_calculated: Option<f64>,
    #[serde(default)] pub valuation: ValuationJson,
    #[serde(default)] pub transactions: Vec<TxJson>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TxJson {
    #[serde(default, deserialize_with = "de_string_or_null")] pub date: String,
    #[serde(default, deserialize_with = "de_string_or_null")] pub description: String,
    #[serde(default, deserialize_with = "de_opt_f64")] pub amount: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")] pub units: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")] pub nav: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_f64")] pub balance: Option<f64>,
    #[serde(rename = "type", default, deserialize_with = "de_string_or_null")] pub tx_type: String,
}
