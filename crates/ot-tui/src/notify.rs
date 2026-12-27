//! Short messages about something that just happened. One shows at a time under the prompt, the others wait by
//! priority; warnings and errors the user did not cause become cards in the corner. What the user reads or
//! copies later belongs in the conversation instead.

use crate::ui::theme;
use ratatui::style::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl Level {
    pub fn color(self) -> Color {
        match self {
            Self::Info => theme::ACCENT,
            Self::Success => theme::TANG,
            Self::Warning => theme::THAM,
            Self::Error => theme::GIAM,
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Info => "",
            Self::Success => "✓ ",
            Self::Warning => "△ ",
            Self::Error => "✘ ",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Notice {
    /// A second one with the same key replaces the first.
    pub key: String,
    pub text: String,
    pub title: Option<String>,
    pub level: Level,
    /// The answer to what the user just did: shown over anything else, and gone when interrupted.
    pub now: bool,
    /// A card in the corner.
    pub toast: bool,
    pub millis: i64,
    /// Keys this one makes stale.
    pub retires: Vec<String>,
}

impl Notice {
    /// With its glyph, unless the text brings one.
    pub fn line(&self) -> String {
        let glyph = self.level.glyph();
        if glyph.is_empty() || self.text.starts_with(glyph.trim()) {
            self.text.clone()
        } else {
            format!("{glyph}{}", self.text)
        }
    }
}

const MAX_TOASTS: usize = 3;

#[derive(Debug, Default)]
pub struct Notifier {
    /// With the time each leaves.
    current: Option<(Notice, i64)>,
    waiting: Vec<Notice>,
    toasts: Vec<(Notice, i64)>,
}

impl Notifier {
    pub fn current(&self) -> Option<&Notice> {
        self.current.as_ref().map(|c| &c.0)
    }

    /// Newest first.
    pub fn toasts(&self) -> impl Iterator<Item = &Notice> {
        self.toasts.iter().map(|t| &t.0)
    }

    pub fn show(&mut self, notice: Notice, now: i64) {
        for key in &notice.retires {
            self.dismiss(key, now);
        }
        let until = now + if notice.millis > 0 { notice.millis } else { 8000 };
        if notice.toast {
            match self.toasts.iter_mut().find(|t| t.0.key == notice.key) {
                Some(same) => *same = (notice, until),
                None => self.toasts.insert(0, (notice, until)),
            }
            self.toasts.truncate(MAX_TOASTS);
            return;
        }
        let same = |n: &Notice| n.key == notice.key;
        let shown = self.current.as_ref().is_some_and(|c| same(&c.0));
        if shown || notice.now || self.current.is_none() {
            // What it interrupts comes back, unless that was just as short-lived.
            if let Some((old, _)) = self.current.take().filter(|c| !shown && !c.0.now) {
                self.waiting.insert(0, old);
            }
            self.waiting.retain(|n| !same(n));
            self.current = Some((notice, until));
        } else {
            match self.waiting.iter_mut().find(|n| n.key == notice.key) {
                Some(old) => *old = notice,
                None => self.waiting.push(notice),
            }
        }
    }

    pub fn dismiss(&mut self, key: &str, now: i64) {
        self.waiting.retain(|n| n.key != key);
        self.toasts.retain(|t| t.0.key != key);
        if self.current.as_ref().is_some_and(|c| c.0.key == key) {
            self.next(now);
        }
    }

    fn next(&mut self, now: i64) {
        let next = (!self.waiting.is_empty()).then(|| self.waiting.remove(0));
        self.current = next.map(|n| {
            let millis = if n.millis > 0 { n.millis } else { 5000 };
            (n, now + millis)
        });
    }

    pub fn tick(&mut self, now: i64) {
        self.toasts.retain(|t| t.1 > now);
        if self.current.as_ref().is_some_and(|c| c.1 <= now) {
            self.next(now);
        }
    }

    /// When the next one leaves.
    pub fn wake(&self) -> Option<i64> {
        self.toasts
            .iter()
            .map(|t| t.1)
            .chain(self.current.as_ref().map(|c| c.1))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(key: &str, now: bool) -> Notice {
        Notice {
            key: key.into(),
            text: format!("tin {key}"),
            now,
            millis: 100,
            ..Notice::default()
        }
    }

    #[test]
    fn one_at_a_time() {
        let mut n = Notifier::default();
        let shown = |n: &Notifier| n.current().map(|c| c.key.clone()).unwrap_or_default();
        for key in ["a", "b", "c"] {
            n.show(notice(key, false), 0);
        }
        assert_eq!(shown(&n), "a");
        n.show(notice("now", true), 10);
        n.show(notice("now", true), 20);
        assert_eq!((shown(&n), n.wake()), ("now".into(), Some(120)));
        n.tick(120);
        // What was interrupted comes before what came later.
        assert_eq!(shown(&n), "a");
        n.dismiss("a", 130);
        assert_eq!(shown(&n), "b");
        n.tick(230);
        assert_eq!(shown(&n), "c");
        n.tick(999);
        assert!(n.current().is_none() && n.wake().is_none());
    }

    #[test]
    fn cards_in_the_corner() {
        let mut n = Notifier::default();
        for key in ["a", "b", "c", "d", "b"] {
            n.show(
                Notice {
                    toast: true,
                    level: Level::Error,
                    ..notice(key, false)
                },
                0,
            );
        }
        assert_eq!(
            n.toasts().map(|t| t.key.as_str()).collect::<Vec<_>>(),
            ["d", "c", "b"]
        );
        n.show(
            Notice {
                retires: vec!["d".into()],
                ..notice("ok", false)
            },
            0,
        );
        assert_eq!(n.toasts().count(), 2);
        assert_eq!(n.toasts().next().map(Notice::line).as_deref(), Some("✘ tin c"));
        n.tick(100);
        assert_eq!(n.toasts().count(), 0);
        ot_golden::check_plain("tui/notify", "noticeText", |a| {
            let level = match a[0]["level"].as_str() {
                Some("success") => Level::Success,
                Some("warning") => Level::Warning,
                Some("error") => Level::Error,
                _ => Level::Info,
            };
            Notice {
                text: a[0]["text"].as_str().unwrap_or_default().into(),
                level,
                ..Notice::default()
            }
            .line()
            .into()
        });
    }
}
