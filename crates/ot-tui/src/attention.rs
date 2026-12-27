//! Tells the terminal what the agent does, for a user who is looking at another window: the progress ring of
//! the tab, and a notification when a turn ends or something waits for them.

use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Done,
    Error,
    Approval,
    Question,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Busy {
    #[default]
    Idle,
    Working,
    Waiting,
}

/// Terminals that draw the ring. Elsewhere the same sequence is a notification.
pub fn draws_progress(env: impl Fn(&str) -> Option<String>) -> bool {
    env("WT_SESSION").is_some_and(|v| !v.is_empty())
        || env("ConEmuANSI").as_deref() == Some("ON")
        || env("TERM_PROGRAM").as_deref() == Some("ghostty")
}

/// How the terminal takes a notification; by its name, as none of them answers a question about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Osc9,
    Osc777,
    Osc99,
    Bell,
}

fn style(env: impl Fn(&str) -> Option<String>) -> Style {
    let program = env("TERM_PROGRAM").unwrap_or_default();
    let term = env("TERM").unwrap_or_default();
    if term.contains("kitty") {
        Style::Osc99
    } else if matches!(program.as_str(), "iTerm.app" | "WezTerm") {
        Style::Osc9
    } else if program == "ghostty" || term.contains("foot") || env("VTE_VERSION").is_some() {
        Style::Osc777
    } else {
        // Windows Terminal flashes its taskbar button for a bell.
        Style::Bell
    }
}

#[derive(Debug)]
pub struct Attention {
    ring: bool,
    style: Style,
    /// None until the terminal says: then the user counts as looking.
    focused: Option<bool>,
    shown: Busy,
    /// Said once per kind until the user comes back.
    said: HashSet<Kind>,
    out: Vec<u8>,
}

impl Attention {
    pub fn new(env: impl Fn(&str) -> Option<String> + Copy) -> Self {
        Self {
            ring: draws_progress(env),
            style: style(env),
            focused: None,
            shown: Busy::Idle,
            said: HashSet::new(),
            out: Vec::new(),
        }
    }

    /// As far as the terminal says.
    pub fn is_seen(&self) -> bool {
        self.focused != Some(false)
    }

    pub fn focus(&mut self, on: bool) {
        self.focused = Some(on);
        if on {
            self.said.clear();
        }
    }

    pub fn busy(&mut self, busy: Busy, enabled: bool) {
        let busy = if enabled { busy } else { Busy::Idle };
        if busy != std::mem::replace(&mut self.shown, busy) && self.ring {
            let ring: &[u8] = match busy {
                Busy::Idle => b"\x1b]9;4;0;0\x07",
                Busy::Working => b"\x1b]9;4;3;0\x07",
                Busy::Waiting => b"\x1b]9;4;4;100\x07",
            };
            self.out.extend_from_slice(ring);
        }
    }

    pub fn call(&mut self, kind: Kind, message: &str, enabled: bool) {
        if !enabled || self.focused != Some(false) || !self.said.insert(kind) {
            return;
        }
        // The message is the model's: nothing in it may end the sequence early.
        let text: String = message
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| if c == ';' { ',' } else { c })
            .collect();
        let sequence = match self.style {
            Style::Osc9 => format!("\x1b]9;{text}\x07"),
            Style::Osc777 => format!("\x1b]777;notify;OpenTrading;{text}\x07"),
            Style::Osc99 => format!("\x1b]99;i=1:d=0;OpenTrading\x1b\\\x1b]99;i=1:p=body;{text}\x1b\\"),
            Style::Bell => "\x07".into(),
        };
        self.out.extend_from_slice(sequence.as_bytes());
    }

    /// The terminal as it was found.
    pub fn end(&mut self) -> Vec<u8> {
        self.busy(Busy::Idle, true);
        self.take()
    }

    /// What to write to the terminal now.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("tui/attention", "drawsProgress", |a| {
            draws_progress(|name| a[0][name].as_str().map(str::to_owned)).into()
        });
    }

    #[test]
    fn only_while_the_user_is_away() {
        let mut a = Attention::new(|n| matches!(n, "WT_SESSION").then(|| "1".into()));
        a.call(Kind::Done, "xong", true);
        a.busy(Busy::Working, true);
        a.busy(Busy::Working, true);
        assert_eq!(a.take(), b"\x1b]9;4;3;0\x07");
        a.focus(false);
        a.call(Kind::Done, "xong", true);
        a.call(Kind::Done, "xong nữa", true);
        assert_eq!(a.take(), b"\x07");
        a.focus(true);
        a.focus(false);
        a.style = Style::Osc777;
        a.call(Kind::Done, "a;\x07b", false);
        a.call(Kind::Done, "a;\x07b", true);
        a.busy(Busy::Idle, true);
        assert_eq!(
            String::from_utf8(a.take()).unwrap(),
            "\x1b]777;notify;OpenTrading;a,b\x07\x1b]9;4;0;0\x07"
        );
    }
}
