//! Patterns with lookaround or back-references, which the `regex` crate leaves out.
//!
//! Spell out ASCII classes (`[0-9A-Za-z_]`) where JavaScript's `\w` and `\b` meant ASCII only.

use fancy_regex::{Captures, Regex};
use std::borrow::Cow;

pub struct Look(Regex);

impl Look {
    /// Panics on a bad pattern: they are all constants.
    pub fn new(pattern: &str) -> Self {
        Self(Regex::new(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}")))
    }

    /// A pattern that gives up (too much backtracking) counts as no match.
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text).unwrap_or(false)
    }

    pub fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        self.0.captures(text).ok().flatten()
    }

    pub fn captures_iter<'t>(&self, text: &'t str) -> impl Iterator<Item = Captures<'t>> {
        self.0.captures_iter(text).map_while(Result::ok)
    }

    pub fn find_iter<'t>(&self, text: &'t str) -> impl Iterator<Item = &'t str> {
        self.0.find_iter(text).map_while(Result::ok).map(|m| m.as_str())
    }

    /// `$1` and `${1}` name groups.
    pub fn replace_all<'t>(&self, text: &'t str, with: &str) -> Cow<'t, str> {
        self.0.try_replacen(text, 0, with).unwrap_or(Cow::Borrowed(text))
    }
}

/// Like [`crate::re!`], for patterns with lookaround.
#[macro_export]
macro_rules! look {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<$crate::look::Look> =
            std::sync::LazyLock::new(|| $crate::look::Look::new($pattern));
        &*RE
    }};
}
