//! Keys by name: "enter", "ctrl+c", "shift+tab", "a".

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    /// The character it types.
    pub types: Option<char>,
    pub shift: bool,
}

impl Key {
    pub fn read(event: &KeyEvent) -> Self {
        let has = |m| event.modifiers.contains(m);
        let (mut ctrl, mut alt, mut shift) = (
            has(KeyModifiers::CONTROL),
            has(KeyModifiers::ALT),
            has(KeyModifiers::SHIFT),
        );
        let base = match event.code {
            KeyCode::Char(c) => {
                // AltGr of Windows arrives as both.
                if ctrl && alt && !c.is_ascii_alphanumeric() {
                    (ctrl, alt) = (false, false);
                }
                // Ctrl+J as the byte it is.
                if c == '\n' || c == '\r' {
                    ctrl = true;
                    "j".into()
                } else if ctrl || alt {
                    c.to_lowercase().to_string()
                } else {
                    shift = false;
                    c.to_string()
                }
            }
            KeyCode::BackTab => {
                shift = true;
                "tab".into()
            }
            KeyCode::Esc => "esc".into(),
            KeyCode::PageUp => "pageup".into(),
            KeyCode::PageDown => "pagedown".into(),
            KeyCode::F(n) => format!("f{n}"),
            other => format!("{other:?}").to_lowercase(),
        };
        let types = if let KeyCode::Char(c) = event.code {
            Some(c).filter(|c| !ctrl && !alt && !c.is_control())
        } else {
            None
        };
        let mut name = String::new();
        for (on, prefix) in [(ctrl, "ctrl+"), (alt, "alt+"), (shift, "shift+")] {
            if on {
                name += prefix;
            }
        }
        Self {
            name: name + &base,
            types,
            shift,
        }
    }

    /// As a test or a paste types it.
    pub fn named(name: &str) -> Self {
        let mut letters = name.chars();
        let types = letters.next().filter(|_| letters.next().is_none());
        Self {
            name: name.into(),
            types,
            shift: name.contains("shift+"),
        }
    }

    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// 1 to 9.
    pub fn digit(&self) -> Option<usize> {
        self.types
            .and_then(|c| c.to_digit(10))
            .filter(|d| *d > 0)
            .map(|d| d as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let name = |code, modifiers| Key::read(&KeyEvent::new(code, modifiers)).name;
        let (none, ctrl) = (KeyModifiers::NONE, KeyModifiers::CONTROL);
        assert_eq!(name(KeyCode::Char('Ă'), KeyModifiers::SHIFT), "Ă");
        assert_eq!(name(KeyCode::Char('C'), ctrl), "ctrl+c");
        assert_eq!(name(KeyCode::BackTab, none), "shift+tab");
        assert_eq!(name(KeyCode::Enter, KeyModifiers::ALT), "alt+enter");
        assert_eq!(name(KeyCode::Char('\n'), none), "ctrl+j");
        assert_eq!(name(KeyCode::PageDown, none), "pagedown");
        assert_eq!(name(KeyCode::Home, ctrl), "ctrl+home");
        // "@" on a German keyboard.
        let at = Key::read(&KeyEvent::new(KeyCode::Char('@'), ctrl | KeyModifiers::ALT));
        assert_eq!((at.name.as_str(), at.types), ("@", Some('@')));
        assert_eq!(Key::read(&KeyEvent::new(KeyCode::Char('v'), ctrl)).types, None);
        assert_eq!(Key::named("7").digit(), Some(7));
    }
}
