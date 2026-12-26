//! The word "ultradesk", typed in a message, lets that request run a playbook. It counts only in what the user
//! typed: not in pasted text, a file, a server's prompt or a notice.

use super::Playbook;
use ot_base::re;
use std::ops::Range;
use std::sync::Arc;

/// How a request came to allow desk runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptIn {
    Keyword,
    /// /desk on.
    Session,
    /// A /<playbook> command.
    Command,
}

/// Where the keyword stands in `text`, in bytes; a letter, a digit or _ beside it makes it part of another word.
pub fn keyword_range(text: &str) -> Option<Range<usize>> {
    let m = re!(r"(?i)(?:^|[^\p{L}\p{N}_])(ultradesk)(?:$|[^\p{L}\p{N}_])").captures(text)?;
    Some(m.get(1)?.range())
}

/// What the transcript says when the user asked for ultradesk and the turn ended without a run: the model saw no
/// playbook that fits, or ignored the reminder. Without it nothing on screen says that none started.
pub fn skipped_note(opt_in: OptIn, playbooks: &[Arc<dyn Playbook>]) -> String {
    if opt_in == OptIn::Command {
        return "ultradesk: model không gọi desk_run nên playbook chưa chạy. Thử lại, hoặc dùng model gọi tool tốt hơn (/model).".into();
    }
    let commands: Vec<String> = playbooks.iter().map(|p| format!("/{}", p.meta().name)).collect();
    format!(
        "ultradesk: model không chạy playbook nào cho yêu cầu này (không khớp playbook, hoặc model bỏ qua). Chạy thẳng một playbook: {} <yêu cầu>; /desk xem các run.",
        commands.join(" · ")
    )
}

/// The reminder that goes with an allowed request: what the playbooks are for and how to start one.
pub fn reminder(opt_in: OptIn, playbooks: &[Arc<dyn Playbook>]) -> String {
    let why = match opt_in {
        OptIn::Keyword => "The user typed ultradesk in this request",
        OptIn::Session => "Ultradesk mode is on for the whole session (/desk on)",
        OptIn::Command => "The user ran a playbook command",
    };
    let scope = if opt_in == OptIn::Session {
        "For a large research request that fits a playbook, run it with desk_run; answer small questions as usual."
    } else {
        "If the request fits a playbook, call desk_run and fill that playbook's key (e.g. sang_loc) with arguments matching its schema. If no playbook fits, work as usual and say briefly why."
    };
    let list: Vec<String> = playbooks
        .iter()
        .map(|p| format!("- {}: {}", p.meta().key(), p.meta().when_to_use))
        .collect();
    format!(
        "{why}. {scope}\nThe run works in the background; its result arrives later in <thong_bao_desk>. After calling desk_run, only say briefly that the run is going (see /desk); do not redo the run's work yourself.\nWhen a skill hint does the same job as a playbook (e.g. comparing several tickers), run the playbook instead of orchestrating the skill yourself.\nPlaybooks:\n{}",
        list.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_word_in_any_case() {
        assert_eq!(
            keyword_range("hãy UltraDesk nhé"),
            Some("hãy ".len().."hãy ".len() + 9)
        );
        assert!(
            ["ultradesking", "xultradesk", "ultradesk_2", "đultradesk", ""]
                .iter()
                .all(|t| keyword_range(t).is_none())
        );
        assert!(
            ["ultradesk", "(ultradesk)", "ultradesk:"]
                .iter()
                .all(|t| keyword_range(t).is_some())
        );
        let text = reminder(OptIn::Keyword, &super::super::playbooks());
        assert!(
            text.contains("- sang_loc: Compare, rank")
                && skipped_note(OptIn::Keyword, &super::super::playbooks()).contains("/tranh-bien · /nganh")
        );
    }
}
