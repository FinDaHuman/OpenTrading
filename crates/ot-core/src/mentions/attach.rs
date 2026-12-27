//! Reading the files a message mentions, before the turn.

use super::{AttachedFile, Attrs, parse_mentions, sent_before};
use crate::fs::state::FileState;
use crate::fs::workspace::Workspace;
use crate::tools::def::Image;
use crate::tools::fs::{ReadOptions, read_path};
use ot_base::{js, re};
use ot_llm::Message;
use ot_llm::retry::group_digits;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use tokio_util::sync::CancellationToken;

const MAX_MENTIONS: usize = 10;
/// Every later request resends the history: a file and a message are cut at these, with a note to read on.
const FILE_CHARS: usize = 20_000;
const TOTAL_CHARS: usize = 50_000;
/// Less room than this left in the message: the file is named, not sent.
const MIN_ROOM: usize = 1_000;

#[derive(Clone, Debug, Default)]
pub struct Attachments {
    /// Text parts for the model, after what the user typed.
    pub parts: Vec<String>,
    pub images: Vec<Image>,
    /// One line each under the user's message.
    pub files: Vec<AttachedFile>,
}

impl Attachments {
    fn add(&mut self, attrs: &Attrs, body: &str, ok: bool, note: String) {
        self.parts.push(attrs.tag(body));
        self.files.push(AttachedFile {
            path: attrs.path.clone(),
            ok,
            note,
        });
    }
}

fn digits(n: usize) -> String {
    group_digits(n as f64)
}

/// "120 dòng", "dòng 1–410/1.400", from read_file's header.
fn lines_note(output: &str) -> Option<String> {
    let number = |m: &str| digits(m.parse().unwrap_or(0));
    let total = re!("· ([0-9]+) (?:lines|pages)")
        .captures(output)
        .map(|m| number(&m[1]))?;
    Some(
        match re!("showing (?:lines|page) ([0-9]+)–([0-9]+)").captures(output) {
            Some(m) => format!("dòng {}–{}/{total}", number(&m[1]), number(&m[2])),
            None => format!("{total} dòng"),
        },
    )
}

/// Cut at a line break under `max` characters, saying where the rest is.
fn capped(output: String, max: usize, display: &str) -> (String, bool) {
    if js::len(&output) <= max + 2_000 {
        return (output, false);
    }
    let head = js::head(&output, max);
    let head = head
        .rfind('\n')
        .filter(|at| *at > 0)
        .map_or(head, |at| &head[..at]);
    (
        format!(
            "{head}\n\n(cut at {} characters to save context; call read_file(path=\"{display}\") with offset/pages to read the rest)",
            digits(max)
        ),
        true,
    )
}

/// Reads the files `text` mentions, when they are in the workspace and exist. `images`: the model takes them.
/// An attached file counts as read for the edit tools.
pub fn attach(
    text: &str,
    workspace: &Workspace,
    state: &FileState,
    history: &[Message],
    images: bool,
    stop: &CancellationToken,
) -> Attachments {
    let mut out = Attachments::default();
    let sent = sent_before(history);
    let mut seen = HashSet::new();
    let mut used = 0;
    for tries in parse_mentions(text) {
        if out.files.len() >= MAX_MENTIONS || stop.is_cancelled() {
            break;
        }
        // The first reading that names something in the workspace; others only look like a path.
        let found = tries
            .into_iter()
            .filter(|m| !m.path.is_empty())
            .find_map(|mention| {
                let path = workspace.resolve(&mention.path);
                let info = workspace
                    .contains(&path)
                    .then(|| fs::metadata(&path).ok())
                    .flatten()?;
                Some((mention, path, info))
            });
        let Some((mention, path, info)) = found else {
            continue;
        };
        let modified = info
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let mut display = workspace.display(&path);
        if info.is_dir() {
            display.push('/');
        }
        let attrs = Attrs {
            path: display.clone(),
            mtime: Some(modified.unwrap_or_default().as_millis().to_string()),
            lines: mention
                .from
                .map(|from| format!("{from}-{}", mention.to.map(|t| t.to_string()).unwrap_or_default())),
            state: None,
        };
        if !seen.insert(attrs.key()) {
            continue;
        }
        if workspace.read_scope(&path).is_some() {
            out.add(&attrs.with("bo_qua"), &format!("The user attached @{display}, but it is a sensitive file (keys, passwords or a network path), so the harness did not read it. If it is really needed, call read_file: the user will be asked."), false, format!("Không tự đọc {display}: file nhạy cảm"));
            continue;
        }
        if sent.contains(&attrs.key()) {
            out.add(
                &attrs.with("da_gui"),
                &format!(
                    "The user attached @{display} again; the file is unchanged from the copy attached above."
                ),
                true,
                format!("{display} (không đổi, đã gửi trước)"),
            );
            continue;
        }
        let room = TOTAL_CHARS.saturating_sub(used);
        if room < MIN_ROOM {
            out.add(&attrs.with("tham_chieu"), &format!("The user attached @{display}, but the message already holds the attachment limit; call read_file(path=\"{display}\") if needed."), true, format!("{display} (chưa gửi nội dung: quá giới hạn của tin nhắn)"));
            continue;
        }
        let cap = FILE_CHARS.min(room);
        let limit = mention
            .from
            .zip(mention.to)
            .map(|(from, to)| (to - from + 1) as usize);
        let offset = mention.from.map(|from| from as usize);
        let range = offset.map(|n| format!(", offset={n}")).unwrap_or_default()
            + &limit.map(|n| format!(", limit={n}")).unwrap_or_default();
        let call = format!("read_file(path=\"{display}\"{range})");
        let options = ReadOptions {
            offset,
            limit,
            max_chars: Some(cap),
            stop: stop.clone(),
            ..ReadOptions::default()
        };
        let reply = match read_path(Path::new(&path), &options, Some(state)) {
            Ok(reply) => reply,
            Err(why) => {
                out.add(
                    &attrs.with("loi"),
                    &format!("The user attached @{display}; the harness called {call} but it failed: {why}"),
                    false,
                    format!("Không đọc được {display}: {why}"),
                );
                continue;
            }
        };
        if !reply.images.is_empty() {
            if images {
                out.images.extend(reply.images);
                out.add(
                    &attrs,
                    &format!(
                        "The user attached the image @{display}; it comes with this message. {}",
                        reply.output
                    ),
                    true,
                    format!("Đã gắn ảnh {display}"),
                );
            } else {
                out.add(
                    &attrs.with("bo_qua"),
                    &format!(
                        "The user attached the image @{display}, but the current model cannot read images."
                    ),
                    false,
                    format!("Không gửi ảnh {display}: model này không đọc được ảnh"),
                );
            }
            continue;
        }
        let lines = lines_note(&reply.output)
            .filter(|_| !info.is_dir())
            .map(|l| format!(" ({l})"))
            .unwrap_or_default();
        let (body, cut) = capped(reply.output, cap, &display);
        used += js::len(&body);
        let what = if info.is_dir() {
            format!("thư mục {display}")
        } else {
            display.clone()
        };
        let note = format!("Đã đọc {what}{lines}{}", if cut { " · đã cắt bớt" } else { "" });
        out.add(&attrs, &format!("The user attached @{display}, so the harness already read it with {call}; no need to read this part again. Result:\n{body}"), true, note);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::agent::shape::user_message;

    #[test]
    fn mentioned_files_are_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a/w");
        fs::create_dir_all(root.join("bao cao")).unwrap();
        fs::write(root.join("a.md"), "một\nhai\nba").unwrap();
        fs::write(root.join("bao cao/anh.png"), "x").unwrap();
        fs::write(root.join(".env"), "KEY=1").unwrap();
        fs::write(root.join("dai.txt"), "dòng\n".repeat(9000)).unwrap();
        fs::write(dir.path().join("ngoai.md"), "x").unwrap();
        let ws = Workspace::with(
            &dir.path().join("nha"),
            &dir.path().join("nha/.ot"),
            &root,
            &[],
            None,
        );
        let state = FileState::default();
        let run = |text: &str, history: &[Message], images| {
            attach(text, &ws, &state, history, images, &CancellationToken::new())
        };
        let notes = |a: &Attachments| a.files.iter().map(|f| f.note.clone()).collect::<Vec<_>>();
        let first = run(
            "xem @a.md, @a.md và @\"bao cao/anh.png\" ban@a.md @khong-co @../../ngoai.md @.env",
            &[],
            true,
        );
        assert_eq!(
            notes(&first),
            [
                "Đã đọc a.md (3 dòng)",
                "Đã gắn ảnh bao cao/anh.png",
                "Không tự đọc .env: file nhạy cảm"
            ]
        );
        assert!(
            first.parts[0].contains("already read it with read_file(path=\"a.md\")")
                && first.parts[0].contains("2\thai")
        );
        assert!(first.images.len() == 1 && !first.parts[2].contains("KEY=1"));
        assert!(state.get(&root.join("a.md")).unwrap().full);
        let history = [user_message("x", &[], &[], &first.parts)];
        assert_eq!(
            notes(&run("@a.md @a.md#L2-3", &history, true)),
            ["a.md (không đổi, đã gửi trước)", "Đã đọc a.md (dòng 2–3/3)"]
        );
        assert_eq!(
            notes(&run("@\"bao cao/anh.png\"", &[], false)),
            ["Không gửi ảnh bao cao/anh.png: model này không đọc được ảnh"]
        );
        assert_eq!(
            notes(&run("@\"bao cao\"", &[], false)),
            ["Đã đọc thư mục bao cao/"]
        );
        let long = run("@dai.txt", &[], true);
        assert!(
            long.files[0].note.starts_with("Đã đọc dai.txt (dòng 1–") && js::len(&long.parts[0]) < 21_000
        );
        fs::write(root.join("sai.xls"), "x").unwrap();
        assert!(!run("@sai.xls", &[], true).files[0].ok);
    }
}
