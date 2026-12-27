//! Times as stored files write them.

use jiff::Timestamp;

/// `2026-12-26T11:40:27.355Z`.
pub fn iso(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string()
}

pub fn iso_now() -> String {
    iso(Timestamp::now())
}
