//! What a notebook form holds while the user types: plain values, never written to disk. Dates are kept as the
//! user reads them (DD/MM/YYYY). Also what a form shows about its own fields: which differ between two drafts,
//! and each length against the store's limit, counted exactly as the store counts.

use crate::memory::render::format_date;
use jiff::civil::Date;
use ot_base::re;
use ot_memory::limits::count_chars;
use ot_memory::types::{
    Confidence, ConstraintKind, ConstraintVersion, LessonVersion, SubjectKind, ThesisVersion,
};
use ot_memory::{Current, ErrorKind, Limit, StoreError};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ConstraintDraft {
    /// None until the user picks one: no default turns every remark into a hard rule.
    pub kind: Option<ConstraintKind>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSubject {
    pub kind: SubjectKind,
    pub alias: String,
    pub sector: Option<SubjectRef>,
    pub other_aliases: Vec<String>,
    pub uppercase_only: bool,
}

/// The subject a thesis or a decision is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubjectChoice {
    Known(i64),
    New(NewSubject),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThesisDraft {
    pub text: String,
    pub detail: Option<String>,
    pub conditions: Vec<String>,
    pub review_by: Option<String>,
}

/// A subject already in the notebook, or a name to create on save.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum SubjectRef {
    Known {
        id: i64,
        display: String,
    },
    New {
        #[serde(rename = "newName")]
        name: String,
        kind: SubjectKind,
    },
}

impl SubjectRef {
    pub fn name(&self) -> &str {
        match self {
            Self::Known { display, .. } => display,
            Self::New { name, .. } => name,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LessonDraft {
    pub title: String,
    pub summary: String,
    pub applies_to: Vec<SubjectRef>,
    pub exceptions: Option<String>,
    pub detail: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DecisionDraft {
    pub action: String,
    pub reason: String,
    pub expectation: Option<String>,
    pub confidence: Option<Confidence>,
    pub review_on: Option<String>,
    pub change_mind: Option<String>,
    /// The thesis version the form showed, never one looked up when saving.
    #[serde(skip)]
    pub basis: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Draft {
    Constraint(ConstraintDraft),
    Thesis(ThesisDraft),
    Lesson(LessonDraft),
    Decision(DecisionDraft),
}

/// The kind of an unknown "applies to" name. Exactly three ASCII letters or digits, any case, is a ticker (fpt,
/// HPG); four or five only in capitals (VN30), since a lowercase word that short is more often a sector.
pub fn guess_kind(name: &str) -> SubjectKind {
    if re!("^(?:[A-Za-z0-9]{3}|[A-Z0-9]{4,5})$").is_match(name.trim()) {
        SubjectKind::Ticker
    } else {
        SubjectKind::Sector
    }
}

/// A typed day ("31/12/2026", "1/2/2027", or ISO) as the store keeps it; none when blank.
pub fn store_day(label: &str, text: Option<&str>) -> Result<Option<String>, StoreError> {
    let Some(value) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let day = match re!(r"^([0-9]{1,2})/([0-9]{1,2})/([0-9]{4})$").captures(value) {
        Some(m) => format!("{}-{:0>2}-{:0>2}", &m[3], &m[2], &m[1]),
        None => value.to_owned(),
    };
    if day.len() == 10 && day.parse::<Date>().is_ok() {
        return Ok(Some(day));
    }
    Err(StoreError::new(
        ErrorKind::Invalid,
        format!("«{label}» phải là ngày dạng DD/MM/YYYY."),
    ))
}

pub fn constraint_draft(c: &ConstraintVersion) -> ConstraintDraft {
    ConstraintDraft {
        kind: Some(c.kind),
        text: c.text.clone(),
    }
}

pub fn thesis_draft(t: &ThesisVersion) -> ThesisDraft {
    ThesisDraft {
        text: t.text.clone(),
        detail: t.detail.clone(),
        conditions: t.conditions.clone(),
        review_by: t.review_by.as_deref().map(format_date),
    }
}

pub fn lesson_draft(l: &LessonVersion, name: impl Fn(i64) -> String) -> LessonDraft {
    LessonDraft {
        title: l.title.clone(),
        summary: l.summary.clone(),
        applies_to: l
            .applies_to
            .iter()
            .map(|id| SubjectRef::Known {
                id: *id,
                display: name(*id),
            })
            .collect(),
        exceptions: l.exceptions.clone(),
        detail: l.detail.clone(),
        tags: l.tags.clone(),
    }
}

/// The record as it is now, on a conflict, with its version.
pub fn current_draft(current: &Current, name: impl Fn(i64) -> String) -> (Draft, i64) {
    match current {
        Current::Constraint(c) => (Draft::Constraint(constraint_draft(c)), c.version),
        Current::Thesis(t) => (Draft::Thesis(thesis_draft(t)), t.version),
        Current::Lesson(l) => (Draft::Lesson(lesson_draft(l, name)), l.version),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftField {
    pub field: String,
    pub label: String,
    pub value: String,
    pub limit: Option<Limit>,
}

/// Every field of a draft in form order, as text.
pub fn draft_fields(draft: &Draft) -> Vec<DraftField> {
    let field = |field: &str, label: &str, value: &str, limit| DraftField {
        field: field.into(),
        label: label.into(),
        value: value.into(),
        limit,
    };
    let or_blank = |v: &Option<String>| v.clone().unwrap_or_default();
    match draft {
        Draft::Constraint(d) => {
            let limit = if d.kind == Some(ConstraintKind::Style) {
                Limit::StyleTotal
            } else {
                Limit::ConstraintItem
            };
            vec![field("text", "Văn bản", &d.text, Some(limit))]
        }
        Draft::Thesis(d) => {
            let mut out = vec![field("text", "Văn bản", &d.text, Some(Limit::ThesisText))];
            for (i, value) in d.conditions.iter().enumerate() {
                out.push(field(
                    &format!("conditions.{i}"),
                    &format!("Điều kiện {}", i + 1),
                    value,
                    Some(Limit::ThesisCondition),
                ));
            }
            out.push(field("reviewBy", "Hạn xem lại", &or_blank(&d.review_by), None));
            out.push(field(
                "detail",
                "Chi tiết",
                &or_blank(&d.detail),
                Some(Limit::ThesisDetail),
            ));
            out
        }
        Draft::Lesson(d) => {
            let subjects: Vec<&str> = d.applies_to.iter().map(SubjectRef::name).collect();
            vec![
                field("title", "Tiêu đề", &d.title, Some(Limit::LessonTitle)),
                field("summary", "Tóm tắt", &d.summary, Some(Limit::LessonSummary)),
                field("appliesTo", "Áp dụng cho", &subjects.join(", "), None),
                field(
                    "exceptions",
                    "Ngoại lệ",
                    &or_blank(&d.exceptions),
                    Some(Limit::LessonExceptions),
                ),
                field(
                    "detail",
                    "Chi tiết",
                    &or_blank(&d.detail),
                    Some(Limit::LessonDetail),
                ),
                field("tags", "Tag", &d.tags.join(", "), None),
            ]
        }
        Draft::Decision(d) => {
            let confidence = match d.confidence {
                None => "",
                Some(Confidence::Low) => "thấp",
                Some(Confidence::Medium) => "vừa",
                Some(Confidence::High) => "cao",
            };
            vec![
                field("action", "Việc", &d.action, Some(Limit::DecisionAction)),
                field("reason", "Lý do", &d.reason, Some(Limit::DecisionReason)),
                field(
                    "expectation",
                    "Kỳ vọng",
                    &or_blank(&d.expectation),
                    Some(Limit::DecisionExpectation),
                ),
                field("confidence", "Mức tự tin", confidence, None),
                field("reviewOn", "Ngày xem lại", &or_blank(&d.review_on), None),
                field(
                    "changeMind",
                    "Điều gì làm đổi ý",
                    &or_blank(&d.change_mind),
                    Some(Limit::DecisionChangeMind),
                ),
            ]
        }
    }
}

/// As the store would keep it: spaces around a value or another Unicode form are not a change.
fn normal(value: &str) -> String {
    value.nfc().collect::<String>().trim().to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FieldChange {
    pub field: String,
    pub label: String,
    pub before: String,
    pub after: String,
}

/// Only the fields that differ; conditions are compared by position, a missing one reads as empty.
pub fn field_changes(before: &Draft, after: &Draft) -> Vec<FieldChange> {
    let (mut before, mut after) = (before.clone(), after.clone());
    let mut out = Vec::new();
    match (&mut before, &mut after) {
        (Draft::Thesis(a), Draft::Thesis(b)) => {
            let n = a.conditions.len().max(b.conditions.len());
            a.conditions.resize(n, String::new());
            b.conditions.resize(n, String::new());
        }
        (
            Draft::Constraint(ConstraintDraft { kind: Some(a), .. }),
            Draft::Constraint(ConstraintDraft { kind: Some(b), .. }),
        ) if a != b => {
            let name = |k: &ConstraintKind| {
                if *k == ConstraintKind::Constraint {
                    "Ràng buộc"
                } else {
                    "Cách trình bày"
                }
            };
            out.push(FieldChange {
                field: "kind".into(),
                label: "Ngăn".into(),
                before: name(a).into(),
                after: name(b).into(),
            });
        }
        _ => {}
    }
    for (x, y) in draft_fields(&before).into_iter().zip(draft_fields(&after)) {
        let (before, after) = (normal(&x.value), normal(&y.value));
        if before != after {
            out.push(FieldChange {
                field: y.field,
                label: y.label,
                before,
                after,
            });
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FieldCount {
    pub field: String,
    pub label: String,
    pub count: usize,
    pub max: usize,
    pub over: bool,
}

/// Each field's length and each list's size. `active`: characters of the kind's other entries, for the total of
/// constraints and styles after this save.
pub fn field_counts(draft: &Draft, active: Option<usize>) -> Vec<FieldCount> {
    let counted = |field: String, label: String, count: usize, limit: Limit| {
        let max = limit.max();
        FieldCount {
            field,
            label,
            count,
            max,
            over: count > max,
        }
    };
    let length = |value: &str| count_chars(&normal(value));
    let fields = draft_fields(draft).into_iter();
    let mut out: Vec<FieldCount> = fields
        .filter_map(|f| Some(counted(f.field, f.label, length(&f.value), f.limit?)))
        .collect();
    match (draft, active) {
        (Draft::Constraint(d), Some(active)) => {
            let style = d.kind == Some(ConstraintKind::Style);
            let (label, limit) = if style {
                ("Tổng cách trình bày", Limit::StyleTotal)
            } else {
                ("Tổng ràng buộc", Limit::ConstraintTotal)
            };
            out.push(counted(
                "total".into(),
                label.into(),
                active + length(&d.text),
                limit,
            ));
        }
        (Draft::Thesis(d), _) => out.push(counted(
            "conditions".into(),
            "Số điều kiện".into(),
            d.conditions.len(),
            Limit::ThesisConditions,
        )),
        (Draft::Lesson(d), _) => {
            for (i, tag) in d.tags.iter().enumerate() {
                out.push(counted(
                    format!("tags.{i}"),
                    format!("Tag {}", i + 1),
                    length(tag),
                    Limit::LessonTag,
                ));
            }
            out.push(counted(
                "tagCount".into(),
                "Số tag".into(),
                d.tags.len(),
                Limit::LessonTags,
            ));
            out.push(counted(
                "appliesToCount".into(),
                "Số chủ đề áp dụng".into(),
                d.applies_to.len(),
                Limit::LessonAppliesTo,
            ));
        }
        _ => {}
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};
    use serde_json::{Value, json};

    pub fn draft(group: &Value, v: &Value) -> Draft {
        let v = plain(v);
        match group.as_str().unwrap() {
            "constraint" => Draft::Constraint(serde_json::from_value(v).unwrap()),
            "thesis" => Draft::Thesis(serde_json::from_value(v).unwrap()),
            "lesson" => Draft::Lesson(serde_json::from_value(v).unwrap()),
            _ => Draft::Decision(serde_json::from_value(v).unwrap()),
        }
    }

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/drafts";
        check_plain(module, "guessKind", |a| {
            guess_kind(a[0].as_str().unwrap()).as_str().into()
        });
        check_plain(module, "toStoreDay", |a| {
            store_day("", a[0].as_str()).map_or("invalid".into(), Value::from)
        });
        let module = "core/memory/notebook/form-model";
        check_plain(module, "draftFields", |a| {
            let field = |f: DraftField| {
                let mut v = json!({ "field": f.field, "label": f.label, "value": f.value });
                if let Some(limit) = f.limit {
                    let name = format!("{limit:?}");
                    v["limit"] = format!("{}{}", name[..1].to_lowercase(), &name[1..]).into();
                }
                v
            };
            draft_fields(&draft(&a[0], &a[1]))
                .into_iter()
                .map(field)
                .collect()
        });
        check_plain(module, "fieldChanges", |a| {
            json!(field_changes(&draft(&a[0], &a[1]), &draft(&a[0], &a[2])))
        });
        check_plain(module, "fieldCounts", |a| {
            let active = a.get(2).and_then(|t| t["activeChars"].as_u64());
            json!(field_counts(&draft(&a[0], &a[1]), active.map(|n| n as usize)))
        });
    }
}
