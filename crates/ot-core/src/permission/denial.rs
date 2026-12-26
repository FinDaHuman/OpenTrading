//! What the model reads when a call does not run. Line 1 is the summary (the UI shows it as the row); the
//! guidance follows after a blank line:
//! - every denial says not to reach the same effect through another tool or command, only a clearly safer
//!   way that does not have that effect;
//! - a block by auto mode, a deny rule or a missing UI also says: go on with independent work, then stop
//!   and explain what was needed, why, and how the USER can allow it;
//! - a plain "no" from the user keeps asking the user what to do instead;
//! - a subagent cannot ask the user: it reports the block in its result.

/// A classifier verdict carried to the denial.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct AutoBlock {
    /// The rule's label, in Vietnamese.
    pub label: Option<String>,
    pub reason: String,
    /// A hard-deny rule: the denial names no way to allow it.
    pub hard: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DenyReason {
    #[default]
    User,
    Cancelled,
    Headless,
    Rule,
    Blocked,
    Classifier,
    Unsaved,
    Rewrite,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct DenyInfo {
    pub reason: DenyReason,
    /// The user's note when denying, or why it is blocked.
    pub message: Option<String>,
    /// Auto mode blocked this call (directly, or before handing it to the user).
    pub auto: Option<AutoBlock>,
}

const AUTO_BLOCK: &str = "Auto mode blocked ";
const USER_DENY: &str = "The user declined to run this tool";
const RULE_DENY: &str = "A block rule of the user's";
const USER_NOTE: &str = "The user's message: ";

// The second of each: as written before the runtime text moved to English (20/11/2026). Sessions saved
// earlier still hold them, so every reader takes both.
pub const AUTO_BLOCK_PREFIXES: [&str; 2] = [AUTO_BLOCK, "Auto mode chặn "];
pub const USER_DENY_PREFIXES: [&str; 2] = [USER_DENY, "Người dùng từ chối chạy tool này"];
pub const RULE_DENY_PREFIXES: [&str; 2] = [RULE_DENY, "Quy tắc chặn của người dùng"];
const USER_NOTES: [&str; 2] = [USER_NOTE, "Lời nhắn của người dùng: "];

const NO_WORKAROUND: &str = "Do not do this same thing with another tool or command (write_file, edit_file, an MCP tool, a subagent, a script, a rewritten command): that works around this decision and will be blocked too. Only a clearly safer way that does not have that effect is allowed (e.g. writing a new file instead of overwriting, or giving the command for the user to run).";
const THEN_STOP: &str = "Carry on with other work that does not depend on this action. If it is essential to finish the request: do everything else, then STOP and tell the user what you meant to do, why it is needed, and how they can allow it; let the user decide.";
const THEN_REPORT: &str = "You are a subagent and cannot ask the user: carry on with the work that does not depend on this action, then state in your result what was blocked, the reason, and why it is needed, so the main agent can tell the user.";
const ALLOW_AUTO: &str = "How to allow it (the user does this; never change the permission settings yourself): /permissions → pick the block → ctrl+r to run it once; name the exact action and its target in a message; switch to ▸ ask before changes (Shift+Tab) to approve it themselves; or add an autoMode.allow rule in ~/.opentrading/config.json.";
const HARD_STOP: &str = "This is a hard rule: the user naming the action in a message, or an autoMode.allow rule, does not clear it. Do not ask the user to allow it. Carry on with other work that does not depend on it, then tell the user it was not done and that they can do it themselves outside OpenTrading.";
const HARD_REPORT: &str = "This is a hard rule: nothing the user or the main agent says clears it. Carry on with the work that does not depend on this action, then state in your result what was blocked and why.";
const ALLOW_RULE: &str = "How to allow it (the user does this; never change the permission settings yourself): remove or edit that rule in /permissions.";

/// "Lý do." with one final period whatever the classifier wrote.
fn labelled(block: &AutoBlock) -> String {
    let label = block
        .label
        .as_deref()
        .filter(|l| !l.is_empty())
        .map(|l| format!(" [{l}]"))
        .unwrap_or_default();
    let reason = block
        .reason
        .trim()
        .trim_end_matches(|c: char| c == '.' || c == '。' || c.is_whitespace());
    format!("{label}: {reason}.")
}

/// What the model reads when the classifier blocks. `subagent`: the caller cannot ask the user.
pub fn blocked_message(tool: &str, block: &AutoBlock, subagent: bool) -> String {
    let head = format!("{AUTO_BLOCK}{tool}{}", labelled(block));
    if block.hard {
        return [
            head.as_str(),
            NO_WORKAROUND,
            if subagent { HARD_REPORT } else { HARD_STOP },
        ]
        .join("\n\n");
    }
    [head.as_str(), NO_WORKAROUND, after_block(subagent), ALLOW_AUTO].join("\n\n")
}

/// After a block the model must not work around: independent work, then stop (or report, in a subagent).
fn after_block(subagent: bool) -> &'static str {
    if subagent { THEN_REPORT } else { THEN_STOP }
}

/// The error the model reads when a call does not run. `tool` is the model-visible name.
pub fn denied_message(decision: &DenyInfo, tool: Option<&str>, subagent: bool) -> String {
    let tool = tool.unwrap_or("this tool");
    let said = |fallback: &str| decision.message.clone().unwrap_or_else(|| fallback.into());
    match decision.reason {
        DenyReason::Cancelled => "The tool call was cancelled.".into(),
        // Not a denial: the tool says how to write the call so that it runs.
        DenyReason::Rewrite => said("Rewrite this call in the form the tool accepts."),
        DenyReason::Unsaved => format!("Could not run: {}.", said("the permission could not be saved")),
        DenyReason::Classifier => {
            let other = AutoBlock {
                reason: "it matches an auto-mode block rule".into(),
                ..AutoBlock::default()
            };
            blocked_message(tool, decision.auto.as_ref().unwrap_or(&other), subagent)
        }
        DenyReason::Headless => match &decision.auto {
            // Auto mode blocked it and wanted the user to decide, but nobody can be asked: it is a block.
            Some(auto) => blocked_message(tool, auto, subagent),
            None => [
                "This call needs the user's confirmation, but there is no interface to ask. Not run.",
                NO_WORKAROUND,
                after_block(subagent),
            ]
            .join("\n\n"),
        },
        DenyReason::Blocked => {
            format!(
                "Could not run: {}. Do not retry the same way.\n\n{NO_WORKAROUND}",
                said("this call is blocked")
            )
        }
        DenyReason::Rule => [
            &format!("{RULE_DENY} (permissions.deny) does not allow {tool}."),
            NO_WORKAROUND,
            after_block(subagent),
            ALLOW_RULE,
        ]
        .join("\n\n"),
        DenyReason::User => {
            let why = decision.auto.as_ref().map(|auto| {
                let labelled = labelled(auto);
                format!(
                    " (auto mode had blocked it{})",
                    labelled.strip_suffix('.').unwrap_or(&labelled)
                )
            });
            let message = decision.message.as_deref().filter(|m| !m.is_empty());
            let note = message.map(|m| format!(" {USER_NOTE}{m}")).unwrap_or_default();
            let head = format!("{USER_DENY}{}.{note}", why.unwrap_or_default());
            let next = match (message, subagent) {
                (Some(_), _) => return format!("{head}\n\n{NO_WORKAROUND}"),
                (None, true) => "Record the declined action in your result.",
                (None, false) => "Do not retry the same call; ask the user what else they want.",
            };
            format!("{head}\n\n{next}\n\n{NO_WORKAROUND}")
        }
    }
}

/// The user's note in a denial the model read (the UI's one-line summary).
pub fn user_note_of(text: &str) -> Option<&str> {
    let rest = USER_NOTES.iter().find_map(|mark| text.split_once(mark))?.1;
    let note = rest.split("\n\n").next()?.trim();
    (!note.is_empty()).then_some(note)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let module = "core/permission/denial";
        let is_agent = |v: Option<&Value>| v.is_some_and(|v| !v.is_null());
        check_plain(module, "blockedMessage", |a| {
            let block = serde_json::from_value(a[1].clone()).unwrap();
            blocked_message(a[0].as_str().unwrap(), &block, is_agent(a.get(2))).into()
        });
        check_plain(module, "deniedMessage", |a| {
            let info = serde_json::from_value(a[0].clone()).unwrap();
            let opts = a.get(1).cloned().unwrap_or_default();
            denied_message(&info, opts["tool"].as_str(), is_agent(opts.get("agent"))).into()
        });
        check_plain(module, "userNoteOf", |a| {
            json!(user_note_of(a[0].as_str().unwrap()))
        });
    }
}
