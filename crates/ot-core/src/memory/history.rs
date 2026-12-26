//! The memory blocks and one-line notes in a list of messages, read from the only two places the notebook
//! writes to: the `<memory_lien_quan>` section of a user message's reminder part, and `memory_read` results.
//! Nothing else counts, so a label the user typed, another tool returned or the model wrote never becomes a
//! block. Stored text never starts a line, so a line that parses as a label there was written by the
//! notebook.
//!
//! The patterns mirror `render`; a test renders every text and reads it back.

use super::render::Note;
use crate::messages::parts;
use crate::prompt::budget::{BUDGET_MARK, LEGACY_BUDGET_MARK};
use crate::reminder::{LEGACY_REMINDER_CAP_MARK, REMINDER_CAP_MARK, REMINDER_TAG};
use ot_base::re;
use ot_llm::message::{Message, Part, Role, ToolOutput};

pub const MEMORY_READ: &str = "memory_read";
/// The reminder section the agent loop puts recalled memory in.
const MEMORY_SECTION: &str = "memory_lien_quan";

/// An item as its label names it: a lesson's number, or a thesis's name exactly as printed (escaped).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ItemRef {
    Lesson(i64),
    Thesis(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryBlock {
    pub item: ItemRef,
    pub version: i64,
    /// Sent in a reminder, not as a `memory_read` result.
    pub in_reminder: bool,
    pub label: String,
    /// The block's lines after the label, as sent.
    pub lines: Vec<String>,
    pub message: usize,
    pub part: usize,
    /// Byte range in that part's text.
    pub start: usize,
    pub end: usize,
    /// False when one of the core's cut marks ends the block early, or the block starts right after one.
    pub complete: bool,
    /// False for a block right after the output cap's mark: the tail may begin mid-line, inside stored text
    /// that looks like a label. Such a label proves nothing, so its item is never "deleted".
    pub label_sure: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryLine {
    /// The note's kind and what it is about.
    Note(String),
    Pointer(String),
    Error(String),
    Masked(ItemRef),
}

fn parse_label(line: &str) -> Option<(ItemRef, i64)> {
    let thesis = re!(
        r"^\[Memory · luận điểm · (.+?) · bản ([0-9]+) · ghi .+? · người dùng tự ghi(?: · thay cho bản [0-9]+ đã gửi trước đó trong phiên)?\]$"
    );
    let lesson = re!(r"^\[Memory · bài học · #([0-9]+) · bản ([0-9]+) · ghi .+? · người dùng tự ghi\]$");
    if let Some(m) = thesis.captures(line) {
        return Some((ItemRef::Thesis(m[1].to_owned()), m[2].parse().ok()?));
    }
    let m = lesson.captures(line)?;
    Some((ItemRef::Lesson(m[1].parse().ok()?), m[2].parse().ok()?))
}

/// A short name for a block's label line, for the user's notice: "HPG bản 3", "bài học #7 bản 2".
pub fn label_title(text: &str) -> Option<String> {
    let (item, version) = parse_label(text.lines().next().unwrap_or_default())?;
    Some(match item {
        ItemRef::Lesson(id) => format!("bài học #{id} bản {version}"),
        ItemRef::Thesis(name) => {
            format!(
                "{} bản {version}",
                name.replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&amp;", "&")
            )
        }
    })
}

fn parse_masked(line: &str) -> Option<ItemRef> {
    if let Some(m) = re!(r"^\[Memory · bài học #([0-9]+) đã bị người dùng xoá\]$").captures(line)
    {
        return m[1].parse().ok().map(ItemRef::Lesson);
    }
    let m = re!(r"^\[Memory · luận điểm (.+?) đã bị người dùng xoá\]$").captures(line)?;
    Some(ItemRef::Thesis(m[1].to_owned()))
}

fn parse_single(line: &str) -> Option<HistoryLine> {
    let Some(note) = line.strip_prefix("[Memory · nhắc] ") else {
        if let Some(m) = re!(r"^\[Memory · lỗi\] Kho memory không mở được: (.*)\.$").captures(line)
        {
            return Some(HistoryLine::Error(m[1].to_owned()));
        }
        return parse_masked(line).map(HistoryLine::Masked);
    };
    let read = "Đọc bằng memory_read nếu cần";
    // The second capture of the first two repeats the first one.
    let twice = [
        (
            "lessonDeleted",
            re!(r"^Bài học #([0-9]+) đã bị người dùng xoá; không dùng nội dung #([0-9]+) phía trên nữa\.$"),
        ),
        (
            "thesisDeleted",
            re!(
                r"^Luận điểm (.+?) đã bị người dùng xoá; không dùng nội dung luận điểm (.+?) phía trên nữa\.$"
            ),
        ),
    ];
    for (name, pattern) in twice {
        if let Some(m) = pattern.captures(note).filter(|m| m[1] == m[2]) {
            return Some(HistoryLine::Note(format!("{name}:{}", &m[1])));
        }
    }
    let note = note
        .strip_suffix(&format!(". {read}."))
        .map_or_else(|| note.to_owned(), |n| format!("{n}. …"));
    let notes = [
        (
            "lessonNewVersion",
            re!(r"^Bài học #([0-9]+) đã có bản ([0-9]+); bản ([0-9]+) phía trên đã cũ\. …$"),
        ),
        (
            "thesisNewVersion",
            re!(r"^Luận điểm (.+?) đã có bản ([0-9]+); bản ([0-9]+) phía trên đã cũ\. …$"),
        ),
        (
            "thesisState",
            re!(r"^Luận điểm (.+?) \(bản ([0-9]+)\) đã chuyển sang trạng thái: (.+?)\.$"),
        ),
        (
            "indexThesisAdded",
            re!(r"^Sổ có thêm luận điểm (.+?), chưa có trong mục lục; đọc bằng memory_read nếu cần\.$"),
        ),
        (
            "indexLessonAdded",
            re!(r"^Sổ có thêm bài học #([0-9]+), chưa có trong mục lục; đọc bằng memory_read nếu cần\.$"),
        ),
        (
            "compacted",
            re!(
                r"^Hội thoại phía trên đã được nén \(mã nén (.+?)\); bản tóm tắt chỉ giữ nhãn memory, cần nội dung thì đọc bằng memory_read\.$"
            ),
        ),
        // By the card id alone: one note per card and state, whatever it was saved as.
        (
            "cardPending",
            re!(r"^Gợi ý lưu (.+?) \(.+?\) đang chờ người dùng xem; không đề xuất lại\.$"),
        ),
        (
            "cardSaved",
            re!(r"^Người dùng đã lưu gợi ý (.+?) thành .+? #[0-9]+\.$"),
        ),
        (
            "cardDismissed",
            re!(r"^Người dùng đã bỏ qua gợi ý (.+?); không đề xuất lại trong phiên này\.$"),
        ),
    ];
    let pointers = [
        (
            "roomless",
            re!(
                r"^Luận điểm (.+?) \(bản ([0-9]+)\) chưa chèn ở lượt này vì hết chỗ; đọc bằng memory_read\.$"
            ),
        ),
        (
            "tooLong",
            re!(r"^Luận điểm (.+?) \(bản ([0-9]+)\) dài hơn giới hạn tự chèn; đọc bằng memory_read\.$"),
        ),
    ];
    let key = |(name, pattern): (&str, &ot_base::Regex)| {
        let m = pattern.captures(&note)?;
        let slots = m.iter().skip(1).flatten().map(|s| s.as_str());
        Some(std::iter::once(name).chain(slots).collect::<Vec<_>>().join(":"))
    };
    notes
        .into_iter()
        .find_map(key)
        .map(HistoryLine::Note)
        .or_else(|| pointers.into_iter().find_map(key).map(HistoryLine::Pointer))
}

impl Note {
    /// What the note is about, as the reader finds it in the history: a note already sent has the same key.
    pub fn key(&self) -> String {
        match parse_single(&self.text()) {
            Some(HistoryLine::Note(key) | HistoryLine::Pointer(key)) => key,
            _ => self.text(),
        }
    }
}

#[derive(PartialEq, Eq)]
enum Cut {
    /// The output cap: what follows is the text's tail.
    Output,
    Budget,
}

fn cut_mark(line: &str) -> Option<Cut> {
    let output = re!(r"^\[\.\.\. (?:[0-9]+ characters omitted|đã lược [0-9]+ ký tự) \.\.\.\]$");
    if output.is_match(line) {
        return Some(Cut::Output);
    }
    let marks = [
        REMINDER_CAP_MARK,
        LEGACY_REMINDER_CAP_MARK,
        BUDGET_MARK,
        LEGACY_BUDGET_MARK,
    ];
    marks.contains(&line).then_some(Cut::Budget)
}

#[derive(Default)]
struct Collector {
    blocks: Vec<HistoryBlock>,
    lines: Vec<HistoryLine>,
    open: Option<HistoryBlock>,
}

impl Collector {
    fn start(
        &mut self,
        at: (usize, usize),
        in_reminder: bool,
        label: &str,
        start: usize,
        sure: bool,
    ) -> bool {
        let Some((item, version)) = parse_label(label) else {
            return false;
        };
        self.close();
        self.open = Some(HistoryBlock {
            item,
            version,
            in_reminder,
            label: label.into(),
            lines: Vec::new(),
            message: at.0,
            part: at.1,
            start,
            end: start + label.len(),
            complete: sure,
            label_sure: sure,
        });
        true
    }

    fn close(&mut self) {
        self.blocks.extend(self.open.take());
    }

    fn cut(&mut self) {
        if let Some(open) = &mut self.open {
            open.complete = false;
        }
        self.close();
    }

    /// The memory section of a reminder part: one item per "- " line, a block's further lines after it.
    fn reminder(&mut self, text: &str, at: (usize, usize)) {
        let open = format!("\n<{MEMORY_SECTION}>\n");
        let Some(from) = text.find(&open).map(|i| i + open.len()) else {
            return;
        };
        // The section may be empty: its closing line then starts with the opening one's line break.
        let close = text[from - 1..]
            .find(&format!("\n</{MEMORY_SECTION}>"))
            .map(|i| from - 1 + i);
        let body = &text[from..close.unwrap_or(text.len()).max(from)];
        let mut start = from;
        for line in body.split('\n') {
            let next = start + line.len() + 1;
            if cut_mark(line).is_some() {
                self.cut();
            } else if let Some(item) = line.strip_prefix("- ") {
                if !self.start(at, true, item, start + 2, true) {
                    self.close();
                    self.lines.extend(parse_single(item));
                }
            } else if let Some(open) = &mut self.open {
                open.lines.push(line.into());
                open.end = start + line.len();
            } else {
                // Every note goes in one item, one "- " for all: the lines after the first carry none.
                self.lines.extend(parse_single(line));
            }
            start = next;
        }
        self.close();
    }

    /// A `memory_read` result: blocks start at a label line and end at a blank line. The output cap keeps the
    /// head and the tail with a mark between; whatever follows the mark is never trusted as whole.
    fn result(&mut self, text: &str, at: (usize, usize)) {
        let (mut after_mark, mut ended, mut start) = (false, false, 0);
        for line in text.split('\n') {
            let here = start;
            start += line.len() + 1;
            if let Some(mark) = cut_mark(line) {
                self.cut();
                ended = false;
                after_mark |= mark == Cut::Output;
                continue;
            }
            // A blank line ends the open block, but the cap writes "\n\n<mark>": whole only if none follows.
            if line.is_empty() {
                ended = self.open.is_some();
                continue;
            }
            if std::mem::take(&mut ended) {
                self.close();
            }
            // The tail's first line is a fragment of something cut: never part of a block.
            let fragment = std::mem::take(&mut after_mark);
            if self.start(at, false, line, here, !fragment) || fragment {
                continue;
            }
            match &mut self.open {
                Some(open) => {
                    open.lines.push(line.into());
                    open.end = here + line.len();
                }
                None => self.lines.extend(parse_masked(line).map(HistoryLine::Masked)),
            }
        }
        self.close();
    }
}

pub fn memory_lines(messages: &[Message]) -> (Vec<HistoryBlock>, Vec<HistoryLine>) {
    let mut out = Collector::default();
    let reminder = format!("<{REMINDER_TAG}>");
    for (index, message) in messages.iter().enumerate() {
        match message.role {
            // The reminder comes first; a later part is what the user typed or attached.
            Role::User => {
                if let Some(Part::Text(first)) = parts(message).first()
                    && first.text.starts_with(&reminder)
                {
                    out.reminder(&first.text, (index, 0));
                }
            }
            Role::Tool => {
                for (at, part) in parts(message).iter().enumerate() {
                    if let Part::ToolResult(result) = part
                        && result.tool_name == MEMORY_READ
                        && let Some(ToolOutput::Text { value }) = &result.output
                    {
                        out.result(value, (index, at));
                    }
                }
            }
            _ => {}
        }
    }
    (out.blocks, out.lines)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub mod tests {
    use super::*;
    use crate::memory::cards::CardKind;
    use crate::memory::render::{self, Note};
    use ot_base::js;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    /// As 0.7.0 described a block, offsets in UTF-16 units.
    fn old_block(b: &HistoryBlock, messages: &[Message]) -> Value {
        let text = match &parts(&messages[b.message])[b.part] {
            Part::Text(t) => &t.text,
            Part::ToolResult(r) => crate::messages::output_text(r.output.as_ref()),
            _ => unreachable!(),
        };
        let at = |byte: usize| js::len(&text[..byte]);
        let (kind, name) = match &b.item {
            ItemRef::Lesson(id) => ("lesson", json!(id)),
            ItemRef::Thesis(name) => ("thesis", json!(name)),
        };
        json!({
            "kind": kind, "ref": name, "version": b.version,
            "channel": if b.in_reminder { "reminder" } else { "tool" },
            "label": b.label, "lines": b.lines,
            "at": { "message": b.message, "part": b.part, "start": at(b.start), "end": at(b.end) },
            "complete": b.complete, "labelSure": b.label_sure,
        })
    }

    /// A recorded block, offsets back in bytes.
    pub fn block(v: &Value, messages: &[Message]) -> HistoryBlock {
        let blocks = memory_lines(messages).0;
        blocks.into_iter().find(|b| old_block(b, messages) == *v).unwrap()
    }

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/history-blocks";
        check_plain(module, "labelTitle", |a| {
            label_title(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "memoryLines", |a| {
            let messages: Vec<Message> = serde_json::from_value(a[0].clone()).unwrap();
            let (blocks, lines) = memory_lines(&messages);
            let line = |line: &HistoryLine| match line {
                HistoryLine::Note(key) => json!({ "kind": "note", "key": key }),
                HistoryLine::Pointer(key) => json!({ "kind": "pointer", "key": key }),
                HistoryLine::Error(reason) => json!({ "kind": "error", "reason": reason }),
                HistoryLine::Masked(ItemRef::Lesson(id)) => {
                    json!({ "kind": "masked", "item": { "kind": "lesson", "ref": id } })
                }
                HistoryLine::Masked(ItemRef::Thesis(n)) => {
                    json!({ "kind": "masked", "item": { "kind": "thesis", "ref": n } })
                }
            };
            json!({
                "blocks": blocks.iter().map(|b| old_block(b, &messages)).collect::<Vec<_>>(),
                "lines": lines.iter().map(line).collect::<Vec<_>>(),
            })
        });
    }

    #[test]
    fn every_note_is_read_back() {
        let name = || "Dầu & khí".to_owned();
        let escaped = "Dầu &amp; khí";
        let notes = [
            (Note::LessonDeleted(7), "lessonDeleted:7".to_owned()),
            (
                Note::LessonNewVersion {
                    id: 7,
                    version: 3,
                    old: 2,
                },
                "lessonNewVersion:7:3:2".into(),
            ),
            (Note::ThesisDeleted(name()), format!("thesisDeleted:{escaped}")),
            (
                Note::ThesisNewVersion {
                    name: name(),
                    version: 3,
                    old: 2,
                },
                format!("thesisNewVersion:{escaped}:3:2"),
            ),
            (
                Note::ThesisState {
                    name: name(),
                    version: 3,
                    state: "closed".into(),
                },
                format!("thesisState:{escaped}:3:đã đóng"),
            ),
            (
                Note::Roomless {
                    name: name(),
                    version: 3,
                },
                format!("roomless:{escaped}:3"),
            ),
            (
                Note::TooLong {
                    name: name(),
                    version: 3,
                },
                format!("tooLong:{escaped}:3"),
            ),
            (
                Note::IndexThesisAdded(name()),
                format!("indexThesisAdded:{escaped}"),
            ),
            (Note::IndexLessonAdded(7), "indexLessonAdded:7".into()),
            (
                Note::CardPending {
                    id: "c1".into(),
                    kind: CardKind::Style,
                },
                "cardPending:c1".into(),
            ),
            (
                Note::CardSaved {
                    id: "c1".into(),
                    group: CardKind::Lesson,
                    number: 4,
                },
                "cardSaved:c1".into(),
            ),
            (Note::CardDismissed("c1".into()), "cardDismissed:c1".into()),
            (Note::Compacted("k9".into()), "compacted:k9".into()),
        ];
        for (note, key) in notes {
            let read = match parse_single(&note.text()) {
                Some(HistoryLine::Note(key) | HistoryLine::Pointer(key)) => key,
                other => panic!("{note:?}: {other:?}"),
            };
            assert_eq!(read, key);
        }
        assert_eq!(
            parse_single(&render::store_error("hỏng")),
            Some(HistoryLine::Error("hỏng".into()))
        );
    }
}
