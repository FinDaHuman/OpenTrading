//! Permission modes (Shift+Tab cycles them).

use ot_base::config::Config;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// ‖ Reads run; a local file write or shell command asks each time, with "switch to ▸" as one of the
    /// answers.
    #[default]
    ReadOnly,
    /// ▸ Every write or command asks; "this session" covers a folder.
    Ask,
    /// ▸▸ A classifier decides instead of the user.
    Auto,
    /// ▸▸▸ Nothing asks, no classifier request either. Only a session started with `--yolo` has it; config
    /// and resume never turn it on. Deny rules, ask rules, blocked calls and the user-only scopes still stop
    /// or ask.
    Bypass,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Bypass => "bypass",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::ReadOnly, Self::Ask, Self::Auto, Self::Bypass]
            .into_iter()
            .find(|m| m.as_str() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "‖ chỉ đọc",
            Self::Ask => "▸ sửa có hỏi",
            Self::Auto => "▸▸ tự động",
            Self::Bypass => "▸▸▸ bỏ qua quyền",
        }
    }

    /// The next mode for Shift+Tab: ‖ → ▸ → ▸▸ (→ ▸▸▸ when started with --yolo) → ‖.
    pub fn next(self, auto: bool, bypass: bool) -> Self {
        let mut order = vec![Self::ReadOnly, Self::Ask];
        order.extend(auto.then_some(Self::Auto));
        order.extend(bypass.then_some(Self::Bypass));
        let at = order.iter().position(|m| *m == self).map_or(0, |i| i + 1);
        order[at % order.len()]
    }

    /// The mode a session opens in. ▸▸ auto that the user never said yes to (set by hand) opens as ▸
    /// instead; the UI then asks.
    pub fn at_start(config: &Config) -> Self {
        match config.str("permissions.defaultMode") {
            Some("auto") if config.flag("permissions.autoAcknowledged") == Some(true) => Self::Auto,
            Some("auto" | "ask") => Self::Ask,
            _ => Self::ReadOnly,
        }
    }

    /// The mode line of the `<quyen_tep>` reminder: what the model may expect when it writes. `present`: the
    /// registered tools (the ‖ line names only write tools it holds). `machine`: a program caller gets the
    /// short ▸▸▸ line; the long one speaks to a person who chose --yolo.
    pub fn note(self, present: Option<&HashSet<String>>, machine: bool) -> String {
        const EXCEPT: &str = "except commands that only compute numbers or only list workspace directories";
        match self {
            Self::ReadOnly => {
                let writers: Vec<&str> = ["write_file", "edit_file"]
                    .into_iter()
                    .filter(|name| present.is_none_or(|p| p.contains(*name)))
                    .collect();
                if writers.is_empty() {
                    return format!("Permission mode: ‖ read-only. Running commands (shell) needs the user's approval each time in a dialog, {EXCEPT}.");
                }
                format!("Permission mode: ‖ read-only. Writing files ({}) and running commands (shell) need the user's approval each time in a dialog, {EXCEPT}; still call these tools when the user wants a file created or changed, rather than pasting the content into the answer.", writers.join(", "))
            }
            Self::Ask => "Permission mode: ▸ ask before changes. The user approves every file write or command in a dialog (they may allow a whole folder, or one command, for the session).".into(),
            Self::Bypass if machine => "Permission mode: ▸▸▸ bypass (the caller is a program): commands and write tools run immediately, nobody approves them. Do not delete or overwrite existing data, do not send data out, do not place real orders or move money; if refused, do not do the same thing another way.".into(),
            Self::Bypass => "Permission mode: ▸▸▸ bypass. The user runs you with --yolo: file writes, commands and write tools run immediately, nobody approves them. So be careful yourself: do only what was asked, do not delete or overwrite existing data or send data out unless the user said so explicitly, and never place real orders or move money, even if asked. The user's block rules, key files, config folders (.git, .opentrading…) and anything outside the workspace still need the user; if refused, do not do the same thing another way.".into(),
            Self::Auto => "Permission mode: ▸▸ auto. The user chose to let you work continuously without asking at each step: a model approves each action on the user's behalf. Go ahead with the routine work the user asked for (reading, creating files in the workspace, running scripts you wrote). Do not delete or overwrite existing data or send data out unless the user said exactly that. Never place real orders or move money, even if asked. If an action is blocked, follow the instructions in the result: do not do the same thing with another tool, command or subagent; carry on with work that does not depend on it; if it is essential, stop, say why and let the user decide.".into(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::Value;

    #[test]
    fn as_before() {
        let module = "core/permission/mode";
        let mode = |v: &Value| Mode::parse(v.as_str().unwrap()).unwrap();
        check_plain(module, "cycleMode", |a| {
            let opts = a.get(1).cloned().unwrap_or_default();
            mode(&a[0])
                .next(opts["auto"] != false, opts["bypass"] == true)
                .as_str()
                .into()
        });
        check_plain(module, "modeNote", |a| {
            let present = a.get(1).and_then(|v| serde_json::from_value(v.clone()).ok());
            mode(&a[0])
                .note(present.as_ref(), a.get(2).is_some_and(|p| p == "machine"))
                .into()
        });
        check_plain(module, "startMode", |a| {
            let config = serde_json::json!({ "permissions": a.first().cloned().unwrap_or_default() });
            let dir = tempfile::tempdir().unwrap();
            let home = ot_base::paths::Home::new(dir.path());
            std::fs::write(home.config_file(), config.to_string()).unwrap();
            Mode::at_start(&Config::load(&home)).as_str().into()
        });
    }
}
