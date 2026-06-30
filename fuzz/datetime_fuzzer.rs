#![no_main]

use chrono::{DateTime, NaiveDate, Utc};
use libfuzzer_sys::fuzz_target;
use serde::Deserialize;

#[derive(Deserialize)]
struct DatetimeCase {
    #[serde(with = "mrp_common::datetime::date")]
    date: NaiveDate,
    #[serde(with = "mrp_common::datetime::datetime")]
    datetime: DateTime<Utc>,
    #[serde(default, with = "mrp_common::datetime::date_opt")]
    maybe_date: Option<NaiveDate>,
    #[serde(default, with = "mrp_common::datetime::datetime_opt")]
    maybe_datetime: Option<DateTime<Utc>>,
}

fuzz_target!(|data: &[u8]| {
    let Ok(parsed) = serde_json::from_slice::<DatetimeCase>(data) else {
        return;
    };

    let _ = mrp_common::datetime::render_date(parsed.date);
    let _ = mrp_common::datetime::render_datetime(parsed.datetime);
    if let Some(date) = parsed.maybe_date {
        let _ = mrp_common::datetime::render_date(date);
    }
    if let Some(datetime) = parsed.maybe_datetime {
        let _ = mrp_common::datetime::render_datetime(datetime);
    }
});
