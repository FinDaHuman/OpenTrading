//! Time as the screen shows it.

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// Milliseconds since 1970.
pub fn now() -> i64 {
    Timestamp::now().as_millisecond()
}

/// Enter this soon after a card took the keys was meant for the prompt under it.
/// Letters this close together are a sentence, not answers to a card.
pub const TYPING: i64 = 800;
pub const ENTER_GRACE: i64 = 400;

/// "12s", "1m 05s", "1h 02m".
pub fn elapsed(millis: i64) -> String {
    let s = millis.max(0) / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

pub fn vietnam(millis: i64) -> jiff::ZonedDateTime {
    let zone = TimeZone::get("Asia/Ho_Chi_Minh").unwrap_or(TimeZone::UTC);
    Timestamp::from_millisecond(millis)
        .unwrap_or_default()
        .to_zoned_datetime(zone)
}

pub fn local(millis: i64) -> jiff::ZonedDateTime {
    Timestamp::from_millisecond(millis)
        .unwrap_or_default()
        .to_zoned_datetime(TimeZone::system())
}

/// "0,3 giây", "11 giây", "1 phút 38 giây".
pub fn spoken(millis: i64) -> String {
    let (ms, s) = (millis.max(0), millis.max(0) / 1000);
    match s {
        _ if ms < 950 => format!("0,{} giây", (ms / 100).max(1)),
        0..60 => format!("{} giây", s.max(1)),
        60..3600 if s % 60 == 0 => format!("{} phút", s / 60),
        60..3600 => format!("{} phút {} giây", s / 60, s % 60),
        _ => format!("{} giờ {} phút", s / 3600, s % 3600 / 60),
    }
}

/// Config `ui.motion`: off, nothing on the screen moves by itself.
static STILL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_motion(on: bool) {
    STILL.store(!on, std::sync::atomic::Ordering::Relaxed);
}

pub fn moves() -> bool {
    !STILL.load(std::sync::atomic::Ordering::Relaxed)
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner(now: i64) -> &'static str {
    if moves() {
        SPINNER[(now / 90).rem_euclid(10) as usize]
    } else {
        "•"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times() {
        assert_eq!(
            [0, 12_900, 65_000, 3_720_000].map(super::elapsed),
            ["0s", "12s", "1m 05s", "1h 02m"]
        );
        assert_eq!(super::vietnam(0).strftime("%H:%M").to_string(), "08:00");
    }
}
