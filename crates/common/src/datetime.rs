//! Response date/time formatting:
//!
//! * Dates render as `MM/DD/YYYY`.
//! * Timestamps render as `MM/DD/YYYY hh:mm:ss AM/PM ±HH:MM` (12-hour with TZ offset).
//!
//! Input parsing is permissive: both ISO-8601 and `MM/DD/YYYY` are accepted on
//! request bodies. Internal storage remains `chrono::NaiveDate` / `DateTime<Utc>`.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const DATE_FORMAT: &str = "%m/%d/%Y";
pub const DATETIME_FORMAT: &str = "%m/%d/%Y %I:%M:%S %p %:z";
const DATETIME_INPUT_FALLBACK: &str = "%m/%d/%Y %I:%M:%S %p";

pub mod date {
    use super::*;

    pub fn serialize<S: Serializer>(value: &NaiveDate, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&value.format(DATE_FORMAT).to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDate, D::Error> {
        let raw = String::deserialize(d)?;
        parse_date(&raw).map_err(serde::de::Error::custom)
    }
}

pub mod date_opt {
    use super::*;

    pub fn serialize<S: Serializer>(value: &Option<NaiveDate>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(d) => s.serialize_str(&d.format(DATE_FORMAT).to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NaiveDate>, D::Error> {
        let raw: Option<String> = Option::deserialize(d)?;
        match raw {
            Some(s) if !s.is_empty() => parse_date(&s).map(Some).map_err(serde::de::Error::custom),
            _ => Ok(None),
        }
    }
}

pub mod datetime {
    use super::*;

    pub fn serialize<S: Serializer>(value: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        let offset = FixedOffset::east_opt(0).expect("0 offset");
        let local = value.with_timezone(&offset);
        s.serialize_str(&local.format(DATETIME_FORMAT).to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let raw = String::deserialize(d)?;
        parse_datetime(&raw).map_err(serde::de::Error::custom)
    }
}

pub mod datetime_opt {
    use super::*;

    pub fn serialize<S: Serializer>(value: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(dt) => datetime::serialize(dt, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateTime<Utc>>, D::Error> {
        let raw: Option<String> = Option::deserialize(d)?;
        match raw {
            Some(s) if !s.is_empty() => parse_datetime(&s).map(Some).map_err(serde::de::Error::custom),
            _ => Ok(None),
        }
    }
}

fn parse_date(raw: &str) -> Result<NaiveDate, String> {
    if let Ok(d) = NaiveDate::parse_from_str(raw, DATE_FORMAT) {
        return Ok(d);
    }
    if let Ok(d) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Ok(d);
    }
    Err(format!("expected MM/DD/YYYY or ISO date, got '{raw}'"))
}

fn parse_datetime(raw: &str) -> Result<DateTime<Utc>, String> {
    if let Ok(dt) = DateTime::parse_from_str(raw, DATETIME_FORMAT) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(naive) = NaiveDateTime::parse_from_str(raw, DATETIME_INPUT_FALLBACK) {
        return Ok(Utc.from_utc_datetime(&naive));
    }
    Err(format!("expected '{DATETIME_FORMAT}' or RFC-3339, got '{raw}'"))
}

/// Helper for handlers that need to render a `chrono` value into the API format
/// outside of serde (e.g. inside a `format!`).
pub fn render_date(d: NaiveDate) -> String {
    d.format(DATE_FORMAT).to_string()
}

pub fn render_datetime(dt: DateTime<Utc>) -> String {
    let offset = FixedOffset::east_opt(0).expect("0 offset");
    dt.with_timezone(&offset).format(DATETIME_FORMAT).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    struct Wrap {
        #[serde(with = "date")]
        d: NaiveDate,
        #[serde(with = "datetime")]
        ts: DateTime<Utc>,
    }

    #[test]
    fn round_trip_via_us_format() {
        let original = Wrap {
            d: NaiveDate::from_ymd_opt(2026, 5, 19).unwrap(),
            ts: Utc.with_ymd_and_hms(2026, 5, 19, 14, 30, 45).unwrap(),
        };
        let json = serde_json::to_string(&original).unwrap();
        assert!(json.contains("05/19/2026"));
        assert!(json.contains("02:30:45 PM"));
        let back: Wrap = serde_json::from_str(&json).unwrap();
        assert_eq!(back.d, original.d);
        assert_eq!(back.ts, original.ts);
    }

    #[test]
    fn accepts_iso_dates_on_input() {
        let json = r#"{"d":"2026-05-19","ts":"2026-05-19T14:30:45Z"}"#;
        let parsed: Wrap = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.d.to_string(), "2026-05-19");
        assert_eq!(parsed.ts.to_rfc3339(), "2026-05-19T14:30:45+00:00");
    }

    #[test]
    fn rejects_garbage() {
        let json = r#"{"d":"not a date","ts":"2026-05-19T14:30:45Z"}"#;
        let parsed: Result<Wrap, _> = serde_json::from_str(json);
        assert!(parsed.is_err());
    }
}
