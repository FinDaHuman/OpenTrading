//! A paste that arrives as typed keys. The Windows console and old terminals send one so, and the Enter inside
//! it would send the prompt half way. Keys closer together than anyone types are a paste.

use crate::ui::key::Key;

/// Between two keys of a paste, in ms. A fast typist needs about 50.
pub const GAP: u64 = 8;
/// Keys in a row before they count as one. Vietnamese input methods send a Backspace and a letter together,
/// never this many.
const MIN: usize = 16;

/// Keys that came at once, as text, when they are a paste.
pub fn pasted(keys: &[Key]) -> Option<String> {
    let letter = |k: &Key| match k.name.as_str() {
        "enter" => Some('\n'),
        "tab" => Some('\t'),
        _ => k.types,
    };
    let text: String = keys.iter().map(letter).collect::<Option<_>>()?;
    // What the user typed while the app was busy ends in their Enter: that one sends.
    (keys.len() >= MIN && !(text.ends_with('\n') && text.trim_end_matches('\n').find('\n').is_none()))
        .then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<Key> {
        text.chars()
            .map(|c| Key::named(&if c == '\n' { "enter".into() } else { c.to_string() }))
            .collect()
    }

    #[test]
    fn only_what_nobody_types() {
        assert_eq!(
            pasted(&keys("dòng một\ndòng hai\n")).as_deref(),
            Some("dòng một\ndòng hai\n")
        );
        assert_eq!(pasted(&keys("giá FPT hôm nay thế nào\n")), None);
        assert_eq!(pasted(&keys("a\nb")), None);
        assert_eq!(
            pasted(&[keys("0123456789012345678"), vec![Key::named("backspace")]].concat()),
            None
        );
    }
}
