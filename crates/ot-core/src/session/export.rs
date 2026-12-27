//! A whole conversation as Markdown, for /save (clipboard) and /export (file). Built from the session file, so
//! turns before a compaction are included and tool outputs are what the model received.

use super::load::Loaded;
use super::transcript::{Item, transcript};
use crate::fs::paths::Platform;
use crate::tools::label::short_label;
use crate::tools::outcome::SOURCE_FAILED_PREFIX;
use jiff::Timestamp;
use jiff::tz::{TimeZone, offset};
use ot_base::paths::Home;
use ot_base::{js, re};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// What an export does not hold: said in the file, so a reader does not take it as complete.
const LIMITS: &str = "> Bản xuất này: output tool là bản model đã nhận (đã cắt theo trần của từng tool, mặc định 30.000 ký tự mỗi kết quả); không gồm hội thoại bên trong subagent và phần suy luận của model; ảnh chỉ còn chỗ đánh dấu.";

/// `18:40:27 26/12/2026`, in Vietnam.
fn when(iso: &str) -> String {
    let at = iso
        .parse::<Timestamp>()
        .map(|t| t.to_zoned_datetime(TimeZone::fixed(offset(7))));
    at.map_or_else(
        |_| iso.to_owned(),
        |t| t.strftime("%H:%M:%S %-d/%-m/%Y").to_string(),
    )
}

/// A code block that the content cannot close early: longer than any backtick run inside.
fn fence(text: &str, lang: &str) -> String {
    let longest = re!("`+").find_iter(text).map(|m| m.len()).max().unwrap_or(0);
    let ticks = "`".repeat((longest + 1).max(3));
    format!("{ticks}{lang}\n{}\n{ticks}", text.trim_end_matches('\n'))
}

/// `label`: a tool call in a few words.
pub fn markdown(loaded: &Loaded, label: impl Fn(&str, &Value) -> String) -> String {
    let s = &loaded.summary;
    let model = s.provider.as_ref().zip(s.model.as_ref());
    let model = model
        .map(|(provider, model)| format!(" · {provider}/{model}"))
        .unwrap_or_default();
    let title = if s.title.is_empty() {
        "(không tiêu đề)"
    } else {
        &s.title
    };
    let mut out = vec![
        format!("# {title}"),
        format!(
            "Phiên `{}` · tạo {} · cập nhật {}{model} · {} lượt",
            s.id,
            when(&s.created_at),
            when(&s.updated_at),
            s.turns
        ),
        LIMITS.into(),
        "---".into(),
    ];
    // One heading per answer, even when it is split by tool calls.
    let mut answering = false;
    for item in transcript(&loaded.display) {
        let ours = matches!(item, Item::Assistant(_) | Item::Tool { .. });
        if ours && !answering {
            out.push("## OpenTrading".into());
        }
        // The reasoning is not exported and does not split an answer.
        answering = ours || (answering && matches!(item, Item::Reasoning(_)));
        match item {
            Item::User { text, .. } => out.extend(["## Bạn".into(), text.trim().into()]),
            Item::Assistant(text) => out.push(text.trim().into()),
            Item::Reasoning(_) => {}
            Item::Tool {
                name,
                input,
                ok,
                output,
                ..
            } => {
                let mark = if !ok {
                    "✗"
                } else if output.starts_with(SOURCE_FAILED_PREFIX) {
                    "!"
                } else {
                    "✓"
                };
                out.extend([
                    format!("#### {mark} {}", short_label(&label(&name, &input))),
                    "**Input**".into(),
                    fence(&js::stringify_pretty(&input), "json"),
                    if ok { "**Output**" } else { "**Lỗi**" }.into(),
                    fence(if output.is_empty() { "(trống)" } else { &output }, ""),
                ]);
            }
            Item::Compact(text) => out.extend([
                "> **Đã nén hội thoại** — tóm tắt thay cho phần trước:".into(),
                text.trim()
                    .split('\n')
                    .map(|l| format!("> {l}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ]),
            Item::Note(text) => out.push(format!("> {text}")),
            Item::AgentNotice(n) => {
                out.push(format!(
                    "> Subagent nền {} ({}) · {} · {}",
                    n.kind, n.description, n.status, n.stats
                ));
            }
        }
    }
    out.join("\n\n") + "\n"
}

/// `/export [path] [--force]`: the file to write and whether an existing one may be replaced. Quotes are
/// allowed, for spaces.
pub fn export_path(home: &Home, args: &str, cwd: &Path, id: &str) -> (PathBuf, bool) {
    let args = args.trim();
    let bare = args
        .strip_suffix("--force")
        .filter(|rest| rest.is_empty() || rest.ends_with(char::is_whitespace));
    let raw = bare.unwrap_or(args).trim();
    let quoted = |quote: char| raw.strip_prefix(quote)?.strip_suffix(quote);
    let raw = quoted('"').or_else(|| quoted('\'')).unwrap_or(raw);
    let name = format!("{id}.md");
    // No path: the session's own file under the data folder; exporting again updates it.
    if raw.is_empty() {
        return (home.dir().join("exports").join(name), true);
    }
    let own_home = raw
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\']));
    let raw = match own_home.zip(std::env::home_dir()) {
        Some((rest, home)) => format!("{}{rest}", home.display()),
        None => raw.to_owned(),
    };
    let mut file = PathBuf::from(Platform::HERE.resolve(&cwd.to_string_lossy(), &raw));
    if raw.ends_with(['/', '\\']) || file.is_dir() {
        file.push(name);
    } else if file.extension().is_none() {
        file.as_mut_os_string().push(".md");
    }
    (file, bare.is_some())
}

/// Writes the export, creating parent folders. Refuses to replace a file unless allowed.
pub fn write_export(file: &Path, text: &str, overwrite: bool) -> Result<(), String> {
    let write = || -> io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut options = OpenOptions::new();
        // Created exclusively without --force: checking first would overwrite a file made in between.
        options
            .write(true)
            .create(overwrite)
            .truncate(overwrite)
            .create_new(!overwrite);
        options.open(file)?.write_all(text.as_bytes())
    };
    write().map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => {
            format!("File đã tồn tại: {}. Thêm --force để ghi đè.", file.display())
        }
        _ => format!("Không ghi được {}: {e}", file.display()),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::{Session, SessionInfo, TurnInfo, load_session};
    use super::*;
    use crate::compact_marker::compact_pair;
    use ot_llm::Message;
    use serde_json::json;

    #[tokio::test]
    async fn a_conversation_as_markdown() {
        let home = tempfile::tempdir().unwrap();
        let home = Home::new(home.path());
        let session = Session::create(&home);
        let turn: Vec<Message> = serde_json::from_value(json!([
            { "role": "user", "content": [{ "type": "text", "text": "<nhac_nho>\nẩn\n</nhac_nho>" }, { "type": "text", "text": "Giá FPT?" }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "Để xem." }, { "type": "tool-call", "toolCallId": "c", "toolName": "quote", "input": { "s": "FPT" } }] },
            { "role": "tool", "content": [{ "type": "tool-result", "toolCallId": "c", "toolName": "quote", "output": { "type": "text", "value": "```\n1\n```" } }] },
            { "role": "assistant", "content": "100." },
        ]))
        .unwrap();
        session.append_turn(
            &turn,
            SessionInfo::default(),
            TurnInfo {
                provider: Some("p".into()),
                model: Some("m".into()),
                ..TurnInfo::default()
            },
        );
        session.append_compact(
            super::super::CompactTrigger::Manual,
            9,
            1,
            &compact_pair("Tóm\ntắt", &[], &[], &[]),
        );
        let loaded = load_session(&home, &session.id, None).await.unwrap();
        let text = markdown(&loaded, |name, _| format!("{name}\n(FPT)"));
        for part in [
            "# Giá FPT?",
            "· p/m · 1 lượt",
            "## Bạn\n\nGiá FPT?",
            "#### ✓ quote (FPT)",
            "````\n```\n1\n```\n````",
            "> Tóm\n> tắt",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert_eq!(
            (text.matches("## OpenTrading").count(), text.contains("ẩn")),
            (1, false)
        );
        assert_eq!(when("2026-01-05T01:02:03Z"), "08:02:03 5/1/2026");
    }

    #[test]
    #[cfg(unix)]
    fn where_an_export_goes() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new("/data");
        let at = |args: &str| {
            let (file, force) = export_path(&home, args, dir.path(), "id1");
            (
                file.to_string_lossy()
                    .replace(&*dir.path().to_string_lossy(), "."),
                force,
            )
        };
        assert_eq!(at(""), ("/data/exports/id1.md".into(), true));
        assert_eq!(at("bao cao"), ("./bao cao.md".into(), false));
        assert_eq!(at("'a b.txt' --force"), ("./a b.txt".into(), true));
        assert_eq!(at("con/"), ("./con/id1.md".into(), false));
        assert_eq!(at("."), ("./id1.md".into(), false));
        assert_eq!(at("x--force"), ("./x--force.md".into(), false));
    }

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/session/export", "fence", |a| {
            fence(
                a[0].as_str().unwrap(),
                a.get(1).and_then(Value::as_str).unwrap_or_default(),
            )
            .into()
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x/y.md");
        write_export(&file, "một", false).unwrap();
        assert!(write_export(&file, "hai", false).unwrap_err().contains("--force"));
        write_export(&file, "hai", true).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "hai");
    }
}
