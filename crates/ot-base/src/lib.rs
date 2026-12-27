//! The bottom layer: the data folder, JSON files shared with 0.7.0, locks, config and keys.
//! Everything here is synchronous; async callers go through `spawn_blocking`.

pub mod auth;
pub mod build;
pub mod config;
pub mod console;
pub mod js;
pub mod lock;
pub mod look;
pub mod paths;
pub mod process;
pub mod store;

pub use paths::Home;

#[doc(hidden)]
pub use regex::{Captures, Regex};

/// Bytes as lowercase hexadecimal, two digits each: how a hash is written.
pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    bytes.as_ref().iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// 32 random hex digits: names of temporary files and ids nobody else can have taken.
pub fn unique_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A regular expression compiled once: `re!(r"^\d+$").is_match(text)`.
///
/// Written for patterns carried over from JavaScript: there `\w`, `\d` and `\b` know only ASCII, so
/// write them as `(?-u:\w)` (or a class) where the text may hold Vietnamese.
#[macro_export]
macro_rules! re {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<$crate::Regex> =
            std::sync::LazyLock::new(|| $crate::Regex::new($pattern).expect("a valid pattern"));
        &*RE
    }};
}

#[cfg(test)]
mod tests {
    #[test]
    fn hexadecimal_keeps_leading_zeros() {
        assert_eq!(super::hex([0x00, 0x0a, 0xff, 0x10]), "000aff10");
        assert_eq!(super::hex([]), "");
    }
}
