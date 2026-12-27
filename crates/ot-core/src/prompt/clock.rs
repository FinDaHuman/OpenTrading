//! Trading-session clock. The schedule is data in `market/calendar.json`, never hard-coded: exchange rules
//! change.

use indexmap::IndexMap;
use jiff::Timestamp;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Deserialize)]
pub struct Slot {
    pub from: String,
    pub to: String,
    pub phase: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    pub verified: bool,
    pub asof: String,
    pub timezone: String,
    /// Inclusive range supported by the sourced holiday notices; the session slots are verified apart.
    pub holiday_range: Option<HolidayRange>,
    pub holidays: Vec<String>,
    pub exchanges: IndexMap<String, Vec<Slot>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct HolidayRange {
    pub from: String,
    pub to: String,
}

impl Calendar {
    /// Whether the sourced holiday notices cover this date (`2026-12-31`). Without a range they say nothing.
    fn covers(&self, date: &str) -> bool {
        let range = self.holiday_range.as_ref();
        range.is_none_or(|r| (r.from.as_str()..=r.to.as_str()).contains(&date))
    }

    pub fn load(file: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// What decides whether the clock needs re-sending: the date and each exchange's phase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockSnapshot {
    pub date: String,
    pub phases: IndexMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExchangeState {
    pub name: String,
    pub phase: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockState {
    pub date: String,
    pub time: String,
    pub weekday: &'static str,
    pub trading_day: bool,
    pub exchanges: Vec<ExchangeState>,
}

impl ClockState {
    pub fn at(now: Timestamp, calendar: &Calendar) -> Self {
        // The one zone this app needs, should a calendar name one that does not exist.
        let zone = TimeZone::get(&calendar.timezone).unwrap_or_else(|_| TimeZone::fixed(jiff::tz::offset(7)));
        let local = now.to_zoned_datetime(zone);
        let date = local.strftime("%Y-%m-%d").to_string();
        let time = local.strftime("%H:%M").to_string();
        let weekday = local.weekday();
        let trading_day =
            !matches!(weekday, Weekday::Saturday | Weekday::Sunday) && !calendar.holidays.contains(&date);
        let known = calendar.covers(&date);
        let state = |slots: &[Slot]| {
            if !trading_day {
                return ("closed-day".to_owned(), "no trading today".to_owned());
            }
            if let Some(slot) = slots.iter().find(|s| time >= s.from && time < s.to) {
                return (slot.phase.clone(), format!("{}, until {}", slot.label, slot.to));
            }
            match slots.first() {
                Some(first) if time < first.from => (
                    "pre-open".into(),
                    format!("not open yet, opens at {}", first.from),
                ),
                _ => ("closed".into(), "closed".into()),
            }
        };
        let exchanges = calendar.exchanges.iter().map(|(name, slots)| {
            let (phase, label) = state(slots);
            ExchangeState {
                name: name.clone(),
                phase,
                // No notice for this year yet: it may be a holiday, so nothing says that the exchange is open.
                label: if trading_day && !known {
                    format!("may be closed, holidays not confirmed for this date; on a trading day it would be: {label}")
                } else {
                    label
                },
            }
        });
        let weekday = match weekday {
            Weekday::Monday => "Monday",
            Weekday::Tuesday => "Tuesday",
            Weekday::Wednesday => "Wednesday",
            Weekday::Thursday => "Thursday",
            Weekday::Friday => "Friday",
            Weekday::Saturday => "Saturday",
            Weekday::Sunday => "Sunday",
        };
        Self {
            exchanges: exchanges.collect(),
            date,
            time,
            weekday,
            trading_day,
        }
    }

    pub fn snapshot(&self) -> ClockSnapshot {
        let phases = self
            .exchanges
            .iter()
            .map(|e| (e.name.clone(), e.phase.clone()))
            .collect();
        ClockSnapshot {
            date: self.date.clone(),
            phases,
        }
    }

    pub fn render(&self, calendar: &Calendar) -> String {
        let mut date = self.date.split('-');
        let mut next = || date.next().unwrap_or_default();
        let (y, m, d) = (next(), next(), next());
        let closed = if self.trading_day {
            ""
        } else {
            " Today is not a trading day."
        };
        let mut lines = vec![format!(
            "As of {} (Vietnam time), {} {d}/{m}/{y}.{closed}",
            self.time, self.weekday
        )];
        lines.extend(self.exchanges.iter().map(|e| format!("{}: {}", e.name, e.label)));
        lines.push(
            "This block is resent only when the session phase changes; call current_time for the exact time."
                .into(),
        );
        if !calendar.verified {
            lines.push(format!("(Trading calendar not verified, data up to {}: remind the user to check the exchange's notices.)", calendar.asof));
        }
        if let Some(HolidayRange { from, to }) = &calendar.holiday_range
            && !calendar.covers(&self.date)
        {
            lines.push(format!("(Holiday calendar not verified for {}; sourced range {from} to {to}. Check the exchange notices before treating this as a trading day.)", self.date));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn calendar(v: Option<&Value>) -> Calendar {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../market/calendar.json");
        v.filter(|v| !v.is_null()).map_or_else(
            || Calendar::load(&file).unwrap(),
            |v| serde_json::from_value(v.clone()).unwrap(),
        )
    }

    fn to_json(s: &ClockState) -> Value {
        let exchanges: Vec<Value> = s
            .exchanges
            .iter()
            .map(|e| json!({ "name": e.name, "phase": e.phase, "label": e.label }))
            .collect();
        json!({ "snapshot": s.snapshot(), "date": s.date, "time": s.time, "weekday": s.weekday,
            "tradingDay": s.trading_day, "exchanges": exchanges })
    }

    #[test]
    fn a_year_without_notices() {
        let calendar = calendar(None);
        let at = |t: &str| ClockState::at(t.parse().unwrap(), &calendar).render(&calendar);
        let known = at("2026-12-31T10:00:00+07:00");
        assert!(
            known.contains("HOSE: ") && !known.contains("may be closed"),
            "{known}"
        );
        let unknown = at("2027-01-01T10:00:00+07:00");
        assert!(
            unknown.contains("HOSE: may be closed, holidays not confirmed"),
            "{unknown}"
        );
        assert!(at("2027-01-02T10:00:00+07:00").contains("no trading today"));
    }

    #[test]
    fn as_before() {
        let module = "core/prompt/market-clock";
        let at = |v: &Value| Timestamp::from_millisecond(v["v"].as_i64().unwrap()).unwrap();
        check_plain(module, "clockState", |a| {
            to_json(&ClockState::at(at(&a[0]), &calendar(a.get(1))))
        });
        check_plain(module, "renderClock", |a| {
            let days = [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ];
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            let state = ClockState {
                date: text(&a[0]["date"]),
                time: text(&a[0]["time"]),
                weekday: days.into_iter().find(|d| a[0]["weekday"] == *d).unwrap(),
                trading_day: a[0]["tradingDay"] == true,
                exchanges: a[0]["exchanges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| ExchangeState {
                        name: text(&e["name"]),
                        phase: text(&e["phase"]),
                        label: text(&e["label"]),
                    })
                    .collect(),
            };
            state.render(&calendar(a.get(1))).into()
        });
        check_plain(module, "sameSnapshot", |a| {
            let snap = |i: usize| {
                a.get(i)
                    .and_then(|v| serde_json::from_value::<ClockSnapshot>(v.clone()).ok())
            };
            (snap(0).is_some() && snap(0) == snap(1)).into()
        });
    }
}
