//! Every text the notebook sends: the system part, the index, labelled blocks, one-line notes. Fixed byte for
//! byte (same data, same bytes) so prompt caching holds and a block in a saved session reads exactly as the
//! model saw it. Stored text goes through `escape` and never starts a line.

use super::binding::{ConstraintLine, labelled_list};
use super::cards::CardKind;
use super::escape::{escape_line, escape_text};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{TimeZone, offset};
use ot_base::{js, re};
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

/// A thesis state as blocks and notes print it.
pub fn state_label(state: &str) -> String {
    match state {
        "watching" => "đang theo dõi".into(),
        "refuted" => "đã bị bác bỏ".into(),
        "closed" => "đã đóng".into(),
        other => escape_line(other),
    }
}

/// dd/mm/yyyy: a stored instant as the Vietnamese calendar day, or a stored calendar day as it is. A value
/// that is not a date (a file damaged outside the app) is shown as stored, never guessed.
pub fn format_date(value: &str) -> String {
    let day = value
        .parse::<Timestamp>()
        .map(|at| at.to_zoned_datetime(TimeZone::fixed(offset(7))).date());
    let day = if value.len() == 10 {
        value.parse::<Date>()
    } else {
        day
    };
    day.map_or_else(|_| escape_line(value), |d| d.strftime("%d/%m/%Y").to_string())
}

/// The system part: the guide, then style in full. The constraints go to every agent in their own block.
pub fn instructions(guide: &str, styles: &[ConstraintLine]) -> String {
    let body = labelled_list("Cách trình bày người dùng muốn:", styles);
    if body.is_empty() {
        guide.to_owned()
    } else {
        format!("{guide}\n\n{}", body.join("\n"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexThesis {
    pub subject_id: i64,
    pub display: String,
    pub sector_display: Option<String>,
    pub state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct IndexLesson {
    pub id: i64,
    pub title: String,
}

fn thesis_name(t: &IndexThesis) -> String {
    let state = (t.state != "watching").then(|| state_label(&t.state));
    let notes: Vec<String> = t
        .sector_display
        .as_deref()
        .map(escape_line)
        .into_iter()
        .chain(state)
        .collect();
    let name = escape_line(&t.display);
    if notes.is_empty() {
        name
    } else {
        format!("{name} ({})", notes.join(", "))
    }
}

/// The newest `t` theses and `l` lessons by name, the rest counted.
fn index_text(theses: &[IndexThesis], lessons: &[IndexLesson], t: usize, l: usize) -> String {
    let (hidden_theses, hidden_lessons) = (theses.len() - t, lessons.len() - l);
    let mut lines = vec!["[Sổ ghi nhớ · mục lục · người dùng tự ghi]".to_owned()];
    if t > 0 {
        let names: Vec<String> = theses[hidden_theses..].iter().map(thesis_name).collect();
        lines.push(format!("Luận điểm: {}", names.join(" · ")));
    }
    if hidden_theses > 0 {
        lines.push(format!("… còn {hidden_theses} luận điểm"));
    }
    if l > 0 {
        let name = |x: &IndexLesson| format!("#{} {}", x.id, escape_line(&x.title));
        let names: Vec<String> = lessons[hidden_lessons..].iter().map(name).collect();
        lines.push(format!("Bài học: {}", names.join(" · ")));
    }
    if hidden_lessons > 0 {
        lines.push(format!("… còn {hidden_lessons} bài, tìm bằng memory_read"));
    }
    lines.push("Đọc nội dung: memory_read".into());
    lines.join("\n")
}

/// Names only, by id. Over `max_chars` the longer list loses its oldest entry until it fits: the newest stay
/// in view and the core never has to cut the index mid-entry.
pub fn index(theses: &[IndexThesis], lessons: &[IndexLesson], max_chars: usize) -> Option<String> {
    let (mut t, mut l) = (theses.len(), lessons.len());
    if t == 0 && l == 0 {
        return None;
    }
    loop {
        let text = index_text(theses, lessons, t, l);
        if js::len(&text) <= max_chars || (t == 0 && l == 0) {
            return Some(text);
        }
        if l >= t { l -= 1 } else { t -= 1 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Thesis {
    pub display: String,
    pub version: i64,
    pub text: String,
    pub conditions: Vec<String>,
    pub review_by: Option<String>,
    pub state: String,
    pub valid_from: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ThesisOptions {
    /// The sector's own thesis: name and version.
    pub sector: Option<Sector>,
    /// The version this block takes the place of, already sent in the session.
    pub replaces: Option<i64>,
    pub detail: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Sector {
    pub display: String,
    pub version: i64,
}

/// Users often start each condition with "Sai nếu"; the block's field label already says it.
fn condition(text: &str) -> String {
    let nfc: String = text.nfc().collect();
    let rest = re!(r"(?i)^\s*sai\s+nếu\s*:?\s*").replace(&nfc, "");
    if rest.is_empty() {
        text.to_owned()
    } else {
        rest.into_owned()
    }
}

pub fn thesis_block(t: &Thesis, options: &ThesisOptions) -> String {
    let replaces = options
        .replaces
        .map(|old| format!(" · thay cho bản {old} đã gửi trước đó trong phiên"));
    let mut lines = vec![
        format!(
            "[Memory · luận điểm · {} · bản {} · ghi {} · người dùng tự ghi{}]",
            escape_line(&t.display),
            t.version,
            format_date(&t.valid_from),
            replaces.unwrap_or_default()
        ),
        format!("Trạng thái: {}", state_label(&t.state)),
        escape_text("Luận điểm: ", &t.text),
    ];
    if !t.conditions.is_empty() {
        let list = t
            .conditions
            .iter()
            .enumerate()
            .map(|(i, c)| format!("({}) {}", i + 1, condition(c)));
        lines.push(escape_text("Sai nếu: ", &list.collect::<Vec<_>>().join("; ")));
    }
    if let Some(day) = t.review_by.as_deref().filter(|d| !d.is_empty()) {
        lines.push(format!("Hạn xem lại: {}", format_date(day)));
    }
    if let Some(sector) = &options.sector {
        let name = escape_line(&sector.display);
        lines.push(format!(
            "Liên quan: luận điểm ngành {name} (bản {}), đọc bằng memory_read",
            sector.version
        ));
    }
    if let Some(detail) = t.detail.as_deref().filter(|d| options.detail && !d.is_empty()) {
        lines.push(escape_text("Chi tiết: ", detail));
    }
    lines.join("\n")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Lesson {
    pub id: i64,
    pub version: i64,
    pub title: String,
    pub summary: String,
    pub applies_to_display: Vec<String>,
    pub exceptions: Option<String>,
    pub detail: Option<String>,
    pub tags: Vec<String>,
    pub created_at: String,
}

pub fn lesson_block(l: &Lesson) -> String {
    let names = |list: &[String]| list.iter().map(|n| escape_line(n)).collect::<Vec<_>>().join(", ");
    let field = |label: &str, text: &Option<String>| {
        text.as_deref()
            .filter(|t| !t.is_empty())
            .map(|t| escape_text(label, t))
    };
    let mut lines = vec![
        format!(
            "[Memory · bài học · #{} · bản {} · ghi {} · người dùng tự ghi]",
            l.id,
            l.version,
            format_date(&l.created_at)
        ),
        escape_text("Tiêu đề: ", &l.title),
        escape_text("Tóm tắt: ", &l.summary),
    ];
    if !l.applies_to_display.is_empty() {
        lines.push(format!("Áp dụng cho: {}", names(&l.applies_to_display)));
    }
    lines.extend(field("Ngoại lệ: ", &l.exceptions));
    lines.extend(field("Chi tiết: ", &l.detail));
    if !l.tags.is_empty() {
        lines.push(format!("Tag: {}", names(&l.tags)));
    }
    lines.join("\n")
}

/// How a card's kind is said to the model and the user.
pub fn card_kind_label(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Constraint => "ràng buộc",
        CardKind::Style => "cách trình bày",
        CardKind::Lesson => "bài học",
    }
}

/// One-line notes about items already sent this session, and pointers to blocks not injected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    LessonDeleted(i64),
    LessonNewVersion {
        id: i64,
        version: i64,
        old: i64,
    },
    ThesisDeleted(String),
    ThesisNewVersion {
        name: String,
        version: i64,
        old: i64,
    },
    ThesisState {
        name: String,
        version: i64,
        state: String,
    },
    Roomless {
        name: String,
        version: i64,
    },
    TooLong {
        name: String,
        version: i64,
    },
    IndexThesisAdded(String),
    IndexLessonAdded(i64),
    CardPending {
        id: String,
        kind: CardKind,
    },
    CardSaved {
        id: String,
        group: CardKind,
        number: i64,
    },
    CardDismissed(String),
    Compacted(String),
}

impl Note {
    pub fn text(&self) -> String {
        let e = |name: &String| escape_line(name);
        let body = match self {
            Self::LessonDeleted(id) => {
                format!("Bài học #{id} đã bị người dùng xoá; không dùng nội dung #{id} phía trên nữa.")
            }
            Self::LessonNewVersion { id, version, old } => format!(
                "Bài học #{id} đã có bản {version}; bản {old} phía trên đã cũ. Đọc bằng memory_read nếu cần."
            ),
            Self::ThesisDeleted(name) => {
                let n = e(name);
                format!(
                    "Luận điểm {n} đã bị người dùng xoá; không dùng nội dung luận điểm {n} phía trên nữa."
                )
            }
            Self::ThesisNewVersion { name, version, old } => format!(
                "Luận điểm {} đã có bản {version}; bản {old} phía trên đã cũ. Đọc bằng memory_read nếu cần.",
                e(name)
            ),
            Self::ThesisState { name, version, state } => {
                format!(
                    "Luận điểm {} (bản {version}) đã chuyển sang trạng thái: {}.",
                    e(name),
                    state_label(state)
                )
            }
            Self::Roomless { name, version } => {
                format!(
                    "Luận điểm {} (bản {version}) chưa chèn ở lượt này vì hết chỗ; đọc bằng memory_read.",
                    e(name)
                )
            }
            Self::TooLong { name, version } => {
                format!(
                    "Luận điểm {} (bản {version}) dài hơn giới hạn tự chèn; đọc bằng memory_read.",
                    e(name)
                )
            }
            Self::IndexThesisAdded(name) => {
                format!(
                    "Sổ có thêm luận điểm {}, chưa có trong mục lục; đọc bằng memory_read nếu cần.",
                    e(name)
                )
            }
            Self::IndexLessonAdded(id) => {
                format!("Sổ có thêm bài học #{id}, chưa có trong mục lục; đọc bằng memory_read nếu cần.")
            }
            Self::CardPending { id, kind } => {
                format!(
                    "Gợi ý lưu {id} ({}) đang chờ người dùng xem; không đề xuất lại.",
                    card_kind_label(*kind)
                )
            }
            Self::CardSaved { id, group, number } => {
                format!(
                    "Người dùng đã lưu gợi ý {id} thành {} #{number}.",
                    card_kind_label(*group)
                )
            }
            Self::CardDismissed(id) => {
                format!("Người dùng đã bỏ qua gợi ý {id}; không đề xuất lại trong phiên này.")
            }
            Self::Compacted(code) => format!(
                "Hội thoại phía trên đã được nén (mã nén {code}); bản tóm tắt chỉ giữ nhãn memory, cần nội dung thì đọc bằng memory_read."
            ),
        };
        format!("[Memory · nhắc] {body}")
    }
}

pub fn store_error(reason: &str) -> String {
    format!("[Memory · lỗi] Kho memory không mở được: {reason}.")
}

/// `memory_read`'s answer when the very version asked for is already in what the model sees. It points at the
/// block by its label: the model is never shown turn numbers.
pub fn lesson_already_shown(id: i64, version: i64) -> String {
    format!(
        "Bài học #{id} bản {version} đã có phía trên trong hội thoại, ở khối có nhãn [Memory · bài học · #{id} · bản {version} · …]; nội dung không đổi."
    )
}

pub fn thesis_already_shown(name: &str, version: i64) -> String {
    format!(
        "Luận điểm {name} bản {version} đã có phía trên trong hội thoại, ở khối có nhãn [Memory · luận điểm · {name} · bản {version} · …]; nội dung không đổi."
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn read<T: serde::de::DeserializeOwned>(v: &Value) -> T {
        serde_json::from_value(v.clone()).unwrap()
    }

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/render";
        check_plain(module, "formatDate", |a| {
            format_date(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "stateLabel", |a| {
            state_label(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "renderInstructions", |a| {
            instructions(a[0].as_str().unwrap(), &read::<Vec<ConstraintLine>>(&a[1])).into()
        });
        check_plain(module, "renderIndex", |a| {
            json!(index(
                &read::<Vec<_>>(&a[0]),
                &read::<Vec<_>>(&a[1]),
                a[2].as_u64().unwrap() as usize
            ))
        });
        check_plain(module, "renderThesisBlock", |a| {
            thesis_block(&read(&a[0]), &a.get(1).map(read).unwrap_or_default()).into()
        });
        check_plain(module, "renderLessonBlock", |a| lesson_block(&read(&a[0])).into());
    }
}
