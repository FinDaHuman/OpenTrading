//! ASP.NET JSON dates ("/Date(1791532464487)/", ms since epoch) as ISO 8601 in Vietnam time. Models cannot
//! read them: one took the Sunday fetch time as the trading date of Friday's data.

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::{TimeZone, offset};
use ot_base::re;

fn vietnam(ms: i64) -> Option<DateTime> {
    Some(
        Timestamp::from_millisecond(ms)
            .ok()?
            .to_zoned_datetime(TimeZone::fixed(offset(7)))
            .datetime(),
    )
}

/// Midnight in Vietnam → "YYYY-MM-DD"; any other time → "YYYY-MM-DDTHH:MM:SS+07:00".
fn iso_from_net_date(ms: i64) -> Option<String> {
    let at = vietnam(ms)?;
    let midnight = at.hour() == 0 && at.minute() == 0 && at.second() == 0;
    Some(
        at.strftime(if midnight {
            "%Y-%m-%d"
        } else {
            "%Y-%m-%dT%H:%M:%S+07:00"
        })
        .to_string(),
    )
}

/// A moment in Vietnam time, "YYYY-MM-DDTHH:MM:SS+07:00".
pub fn vn_stamp(at: Timestamp) -> String {
    vietnam(at.as_millisecond())
        .map(|d| d.strftime("%Y-%m-%dT%H:%M:%S+07:00").to_string())
        .unwrap_or_default()
}

/// The day in Vietnam, "YYYY-MM-DD".
pub fn vn_day(at: Timestamp) -> String {
    vietnam(at.as_millisecond())
        .map(|d| d.strftime("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Every quoted .NET date in a tool's text output, rewritten; anything else unchanged.
pub fn normalize_net_dates(text: &str) -> String {
    if !text.contains("Date(") {
        return text.to_owned();
    }
    let date = re!(r#""\\?/Date\((-?[0-9]{1,15})(?:[+-][0-9]{4})?\)\\?/""#);
    let iso = |m: &ot_base::Captures| {
        let iso = m[1].parse().ok().and_then(iso_from_net_date);
        iso.map_or_else(|| m[0].to_owned(), |iso| format!("\"{iso}\""))
    };
    date.replace_all(text, iso).into_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let module = "core/tools/net-dates";
        let at = |v: &Value| Timestamp::from_millisecond(v.as_i64().unwrap()).unwrap();
        check_plain(module, "isoFromNetDate", |a| {
            json!(a[0].as_i64().and_then(iso_from_net_date))
        });
        check_plain(module, "normalizeNetDates", |a| {
            normalize_net_dates(a[0].as_str().unwrap()).into()
        });
        for case in ot_golden::calls(module, "vnDay")
            .into_iter()
            .filter(|c| c.args.first().is_some_and(Value::is_i64))
        {
            assert_eq!(json!(vn_day(at(&case.args[0]))), case.outcome.unwrap());
        }
        for case in ot_golden::calls(module, "vnStamp")
            .into_iter()
            .filter(|c| c.args.first().is_some_and(Value::is_i64))
        {
            assert_eq!(json!(vn_stamp(at(&case.args[0]))), case.outcome.unwrap());
        }
    }
}
