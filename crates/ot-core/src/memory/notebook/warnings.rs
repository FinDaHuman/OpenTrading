//! Warnings a form shows before saving. None stops a save: a pattern cannot know the user's intent, so a wrong
//! warning costs one key press while a block would stop a legitimate entry. Messages name the pattern, never the
//! text.

use super::admin::{Entry, Group};
use super::drafts::{Draft, ThesisDraft, draft_fields};
use super::pack::{char_limit, recalled_length};
use super::topics::fold_name;
use crate::memory::render::{Sector, Thesis, ThesisOptions, thesis_block};
use crate::prompt::budget::Tier;
use ot_base::look;
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarningKind {
    /// A hard rule saved as a lesson stops being always applied, and nobody is told.
    HardRule,
    /// A price or a forecast: read back as a fact later, it would be a made-up number.
    Figure,
    Duplicate,
    TooLong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub kind: WarningKind,
    pub field: String,
    pub message: String,
    /// The entry it repeats.
    pub duplicate_of: Option<(Group, i64)>,
}

fn lower(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

/// Whole words, with diacritics or typed without them. "cấm" has no bare form: bare it is "cảm" and "cám" too.
fn hard_rule(text: &str) -> Option<&'static str> {
    let text = format!("{}\n{}", lower(text), fold_name(text));
    let found =
        look!(r"(?<![\p{L}\p{N}])(không\s+bao\s+giờ|khong\s+bao\s+gio)(?![\p{L}\p{N}])").is_match(&text);
    let never =
        look!(r"(?<![\p{L}\p{N}])(tuyệt\s+đối\s+không|tuyet\s+doi\s+khong)(?![\p{L}\p{N}])").is_match(&text);
    let banned = look!(r"(?<![\p{L}\p{N}])cấm(?![\p{L}\p{N}])").is_match(&text);
    let not_allowed = look!(r"(?<![\p{L}\p{N}])(không\s+được|khong\s+duoc)(?![\p{L}\p{N}])").is_match(&text);
    let cap = look!(r"(?<![\p{L}\p{N}])(tối\s+đa|toi\s+da)\s*[0-9]+(?:[.,][0-9]+)?\s*%").is_match(&text);
    let rules = [
        (found, "không bao giờ"),
        (never, "tuyệt đối không"),
        (banned, "cấm"),
        (not_allowed, "không được"),
        (cap, "tối đa … %"),
    ];
    rules.into_iter().find(|(hit, _)| *hit).map(|(_, label)| label)
}

/// A number with a currency unit, or the words of a price or a forecast. A number or a percentage alone is a
/// threshold.
fn is_figure(text: &str) -> bool {
    let text = lower(text);
    look!(r"[0-9][0-9.,]*\s*(?:đồng|đ|vnđ|vnd|nghìn|ngàn|k|triệu|tỷ|tỉ)(?![\p{L}\p{N}])").is_match(&text)
        || look!(r"(?<![\p{L}\p{N}])(?:giá\s+mục\s+tiêu|giá\s+hiện\s+tại|dự\s+báo|sẽ\s+lên|sẽ\s+xuống|sẽ\s+đạt)(?![\p{L}\p{N}])").is_match(&text)
}

/// `edited`: the entry being edited, which does not repeat itself.
fn duplicate(lesson: bool, value: &str, existing: &[Entry], edited: Option<(Group, i64)>) -> Option<Warning> {
    let key = fold_name(value);
    // Constraints and styles share one sequence of numbers; lessons have their own.
    let same = |e: &&Entry| {
        edited.is_none_or(|(group, id)| id != e.id || (group == Group::Lesson) != (e.group == Group::Lesson))
    };
    let compared = existing
        .iter()
        .filter(|e| matches!(e.group, Group::Constraint | Group::Style | Group::Lesson));
    let hit = compared
        .filter(same)
        .find(|e| !key.is_empty() && fold_name(e.text.as_ref().unwrap_or(&e.title)) == key)?;
    let id = hit.id;
    let message = match hit.group {
        Group::Constraint => format!("Trùng ràng buộc #{id}."),
        Group::Style => format!("Trùng cách trình bày #{id}."),
        _ if lesson => format!("Trùng tiêu đề bài học #{id}. Sửa #{id} trong /memory thay vì tạo mới?"),
        _ => format!("Trùng tiêu đề bài học #{id}."),
    };
    let field = if lesson { "title" } else { "text" }.into();
    Some(Warning {
        kind: WarningKind::Duplicate,
        field,
        message,
        duplicate_of: Some((hit.group, id)),
    })
}

/// A thesis whose block is longer than a turn can carry never goes in on its own: the model only gets a pointer
/// and must call memory_read.
fn too_long(d: &ThesisDraft) -> Option<Warning> {
    let thesis = Thesis {
        display: "MÃ".into(),
        version: 1,
        text: d.text.clone(),
        conditions: d.conditions.clone(),
        review_by: d.review_by.clone(),
        state: "watching".into(),
        ..Thesis::default()
    };
    let sector = Some(Sector {
        display: "Ngành".into(),
        version: 1,
    });
    let length = recalled_length([thesis_block(
        &thesis,
        &ThesisOptions {
            sector,
            ..ThesisOptions::default()
        },
    )
    .as_str()]);
    if length <= char_limit(None) {
        return None;
    }
    let message = if length > char_limit(Some(Tier::A)) {
        format!(
            "Luận điểm dài {length} ký tự, quá giới hạn tự chèn của mọi model: model chỉ thấy tên và phải tự đọc bằng memory_read. Rút gọn luận điểm hoặc chuyển bớt sang Chi tiết."
        )
    } else {
        format!(
            "Luận điểm dài {length} ký tự: model nhỏ (ngữ cảnh dưới 64k) không được tự chèn, chỉ thấy tên và phải tự đọc bằng memory_read. Rút gọn hoặc chuyển bớt sang Chi tiết nếu dùng model nhỏ."
        )
    };
    Some(Warning {
        kind: WarningKind::TooLong,
        field: "text".into(),
        message,
        duplicate_of: None,
    })
}

pub fn draft_warnings(draft: &Draft, existing: &[Entry], edited: Option<(Group, i64)>) -> Vec<Warning> {
    let plain = |kind, field: &str, message: String| Warning {
        kind,
        field: field.into(),
        message,
        duplicate_of: None,
    };
    let mut out = Vec::new();
    if let Draft::Lesson(d) = draft {
        for (field, text) in [("title", &d.title), ("summary", &d.summary)] {
            if let Some(label) = hard_rule(text) {
                let message = format!(
                    "Câu này có dạng một luật cứng («{label}»). Bài học chỉ được model đọc khi cần, không luôn được áp dụng. Muốn luôn áp dụng thì lưu thành ràng buộc."
                );
                out.push(plain(WarningKind::HardRule, field, message));
            }
        }
    }
    for f in draft_fields(draft) {
        if !matches!(f.field.as_str(), "appliesTo" | "tags" | "confidence") && is_figure(&f.value) {
            let message = "Có vẻ đây là giá hoặc dự báo. Sổ ghi nhớ không phải nguồn số liệu; model sẽ lấy số mới bằng tool. Vẫn lưu nếu đây là ngưỡng của bạn.";
            out.push(plain(WarningKind::Figure, &f.field, message.into()));
        }
    }
    match draft {
        Draft::Thesis(d) => out.extend(too_long(d)),
        Draft::Constraint(d) => out.extend(duplicate(false, &d.text, existing, edited)),
        Draft::Lesson(d) => out.extend(duplicate(true, &d.title, existing, edited)),
        Draft::Decision(_) => {}
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::memory::notebook::drafts::tests::draft;
    use ot_golden::{check_plain, plain};
    use serde_json::json;

    #[test]
    fn as_before() {
        check_plain("core/memory/notebook/warnings", "draftWarnings", |a| {
            let existing: Vec<Entry> = serde_json::from_value(plain(&a[2])).unwrap();
            let edited = a.get(3).filter(|s| s["id"].is_i64()).map(|s| {
                (
                    serde_json::from_value(s["group"].clone()).unwrap(),
                    s["id"].as_i64().unwrap(),
                )
            });
            let warning = |w: Warning| {
                let kind = match w.kind {
                    WarningKind::HardRule => "hard_rule",
                    WarningKind::Figure => "figure",
                    WarningKind::Duplicate => "duplicate",
                    WarningKind::TooLong => "too_long",
                };
                let mut v = json!({ "kind": kind, "field": w.field, "message": w.message });
                if let Some((group, id)) = w.duplicate_of {
                    v["duplicateOf"] = json!({ "group": group, "id": id });
                }
                v
            };
            draft_warnings(&draft(&a[0], &a[1]), &existing, edited)
                .into_iter()
                .map(warning)
                .collect()
        });
    }
}
