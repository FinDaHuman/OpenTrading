//! Characters the terminal's font has. Widgets write the full set; what goes to the terminal passes here, cell
//! by cell, so no widget has to know.
//!
//! The old Windows console draws with one font and borrows from no other: Consolas has no ticks, no braille and
//! no eighth blocks, and shows a box for each.

/// Config `ui.glyphs`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Glyphs {
    #[default]
    Full,
    /// Every one is in Consolas and in Lucida Console.
    Safe,
    Ascii,
}

/// What each character becomes: safe, then ASCII. One cell for one cell, so that nothing moves.
const TABLE: &[(&str, &str, &str)] = &[
    ("✓", "√", "v"),
    ("✘", "×", "x"),
    ("›", "›", ">"),
    ("‹", "‹", "<"),
    ("▸", "►", ">"),
    ("▾", "▼", "v"),
    ("◂", "◄", "<"),
    ("•", "•", "*"),
    ("◦", "○", "o"),
    ("●", "●", "*"),
    ("○◌", "○", "o"),
    ("◉", "◙", "*"),
    ("◐", "◘", "*"),
    ("◆◈", "■", "*"),
    ("◇", "○", "o"),
    ("△▲", "▲", "^"),
    ("▼", "▼", "v"),
    ("★", "*", "*"),
    ("■▪", "■", "#"),
    ("↺", "«", "<"),
    ("◷⌕", "○", "o"),
    ("⚿※✻✢✳✶✽✦⬡", "*", "*"),
    ("‖", "║", "|"),
    ("①", "1", "1"),
    ("②", "2", "2"),
    ("③", "3", "3"),
    ("④", "4", "4"),
    ("╭", "┌", "+"),
    ("╮", "┐", "+"),
    ("╰", "└", "+"),
    ("╯", "┘", "+"),
    ("┌", "┌", "+"),
    ("┐", "┐", "+"),
    ("└", "└", "+"),
    ("┘", "┘", "+"),
    ("┝├", "├", "+"),
    ("┥┤", "┤", "+"),
    ("┿┼", "┼", "+"),
    ("┬", "┬", "+"),
    ("┴", "┴", "+"),
    ("─━╌╸", "─", "-"),
    ("│┃┊╵╷▕", "│", "|"),
    ("▁▂", "_", "_"),
    ("▃▄▅", "▄", "#"),
    ("▆▇█", "█", "#"),
    ("▀▔", "▀", "\""),
    ("▉▊▋", "█", "#"),
    ("▌▍▎", "▌", "|"),
    ("▏", "│", "|"),
    ("▐", "▐", "|"),
    ("░", "░", "."),
    ("▒", "▒", ":"),
    ("▓", "▓", "#"),
    ("·", "·", "."),
    ("…", "…", "~"),
    ("–—−", "–", "-"),
    ("×", "×", "x"),
    ("≈", "≈", "~"),
    ("→", "→", ">"),
    ("←", "←", "<"),
    ("↑", "↑", "^"),
    ("↓", "↓", "v"),
    ("↔", "↔", "="),
];

/// What the font lacks, for what looks like nothing without it.
#[cfg(not(test))]
static SHOWN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

// Each test draws on a thread of its own: one that tries other characters must not change the pictures of the rest.
#[cfg(test)]
thread_local!(static SHOWN: std::sync::atomic::AtomicU8 = const { std::sync::atomic::AtomicU8::new(0) });

fn shown<T>(with: impl FnOnce(&std::sync::atomic::AtomicU8) -> T) -> T {
    #[cfg(test)]
    return SHOWN.with(with);
    #[cfg(not(test))]
    with(&SHOWN)
}

/// What widgets that would look like nothing without a character have to know.
pub fn set(glyphs: Glyphs) {
    let lacks = match glyphs {
        Glyphs::Full => 0,
        Glyphs::Safe => 1,
        Glyphs::Ascii => 2,
    };
    shown(|s| s.store(lacks, std::sync::atomic::Ordering::Relaxed));
}

/// Whether the font draws braille.
pub fn has_dots() -> bool {
    shown(|s| s.load(std::sync::atomic::Ordering::Relaxed)) == 0
}

/// Whether it has half blocks.
pub fn has_halves() -> bool {
    shown(|s| s.load(std::sync::atomic::Ordering::Relaxed)) < 2
}

impl Glyphs {
    /// `setting`: config `ui.glyphs`, where anything but a set means "find out".
    pub fn of(setting: Option<&str>, env: impl Fn(&str) -> Option<String>, windows: bool) -> Self {
        match setting {
            Some("full") => return Self::Full,
            Some("safe") => return Self::Safe,
            Some("ascii") => return Self::Ascii,
            _ => {}
        }
        let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        if windows {
            // Windows Terminal and the editors' terminals borrow what their font lacks.
            let known =
                set("WT_SESSION") || set("TERM_PROGRAM") || set("ALACRITTY_WINDOW_ID") || set("ConEmuPID");
            return if known { Self::Full } else { Self::Safe };
        }
        if matches!(env("TERM").as_deref(), Some("linux" | "dumb")) {
            Self::Ascii
        } else {
            Self::Full
        }
    }

    pub fn show(self, symbol: &str) -> &str {
        let mut letters = symbol.chars();
        let (Some(letter), None) = (letters.next(), letters.next()) else {
            return symbol;
        };
        if self == Self::Full || letter.is_ascii() {
            return symbol;
        }
        if ('\u{2800}'..='\u{28FF}').contains(&letter) {
            // The spinner's dots, by how far round they are; a dot of the start screen's line.
            const TURN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            let safe = self == Self::Safe;
            return match TURN.iter().position(|t| *t == letter) {
                Some(at) => [
                    if safe { "│" } else { "|" },
                    "/",
                    if safe { "–" } else { "-" },
                    "\\",
                ][at % 4],
                None if safe => "·",
                None => ".",
            };
        }
        let found = TABLE.iter().find(|(full, ..)| full.contains(letter));
        found.map_or(
            symbol,
            |(_, safe, ascii)| if self == Self::Safe { safe } else { ascii },
        )
    }

    /// Characters the safe set may use beside letters: in both fonts of the old console.
    #[cfg(test)]
    pub fn is_safe(letter: char) -> bool {
        let vietnamese =
            letter.is_alphanumeric() || letter == '₫' || ('\u{300}'..='\u{36F}').contains(&letter);
        letter.is_ascii()
            || vietnamese
            || "√×‹›►▼◄•○●◙◘■▲«»║┌┐└┘├┤┼┬┴─│_▄█▀▌▐░▒▓·…–—−≈→←↑↓↔°²³±“”‘’".contains(letter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cell_for_one_cell() {
        for (full, safe, ascii) in TABLE {
            assert!(safe.chars().all(Glyphs::is_safe) && ascii.is_ascii(), "{full}");
            for text in [safe, ascii] {
                assert_eq!(
                    (text.chars().count(), crate::ui::text::cells(text)),
                    (1, 1),
                    "{full}"
                );
            }
        }
        assert_eq!(
            (
                Glyphs::Safe.show("✓"),
                Glyphs::Ascii.show("⠙"),
                Glyphs::Full.show("✓")
            ),
            ("√", "/", "✓")
        );
        assert_eq!((Glyphs::Safe.show("ệ"), Glyphs::Safe.show("⡇")), ("ệ", "·"));
    }

    #[test]
    fn which_set() {
        let of = |setting, pair: (&'static str, &'static str), windows| {
            Glyphs::of(
                setting,
                move |name| (name == pair.0).then(|| pair.1.to_owned()),
                windows,
            )
        };
        assert_eq!(of(None, ("X", ""), true), Glyphs::Safe);
        assert_eq!(of(Some("auto"), ("WT_SESSION", "a"), true), Glyphs::Full);
        assert_eq!(of(None, ("TERM", "linux"), false), Glyphs::Ascii);
        assert_eq!(of(None, ("TERM", "xterm-256color"), false), Glyphs::Full);
        assert_eq!(of(Some("ascii"), ("WT_SESSION", "a"), true), Glyphs::Ascii);
    }
}
