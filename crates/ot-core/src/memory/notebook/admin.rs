//! The user's side of the notebook, for the /memory screen and its forms: every kind, decisions included, and
//! every write, each checked against the version on screen. A save is one transaction: its new subjects and its
//! content are all stored, or nothing is. Store errors become what the screen says here, and only here.

use super::Notebook;
use super::drafts::{
    ConstraintDraft, DecisionDraft, LessonDraft, NewSubject, SubjectChoice, SubjectRef, ThesisDraft,
    store_day,
};
use super::export::{render_folder, render_markdown, write_file, write_folder};
use crate::memory::render::{format_date, state_label};
use ot_memory::limits::count_chars;
use ot_memory::types::{
    ConstraintKind, ConstraintVersion, DecisionInput, Entry as Stored, LessonInput, LessonVersion, Saved,
    Source, Subject, SubjectInput, SubjectKind, ThesisInput, ThesisState, ThesisVersion,
};
use ot_memory::{Current, ErrorKind, Reader, StoreError, Writer, alias_key};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Constraint,
    Style,
    Thesis,
    Lesson,
    Decision,
}

impl Group {
    pub const ALL: [Self; 5] = [
        Self::Constraint,
        Self::Style,
        Self::Thesis,
        Self::Lesson,
        Self::Decision,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Constraint => "Ràng buộc",
            Self::Style => "Cách trình bày",
            Self::Thesis => "Luận điểm",
            Self::Lesson => "Bài học",
            Self::Decision => "Quyết định",
        }
    }
}

/// One line of the /memory list, with everything stored behind it (plain text: a screen, not a prompt).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub group: Group,
    /// A thesis has its subject's number.
    pub id: i64,
    /// None for decisions: they are added, never revised.
    #[serde(default)]
    pub version: Option<i64>,
    pub title: String,
    pub detail: String,
    #[serde(default)]
    pub state: Option<String>,
    pub created_at: String,
    /// What duplicates are checked on: a constraint's or style's whole text, a lesson's title.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// Edited elsewhere; the record as it is now.
    Conflict(Box<Current>),
    /// Deleted elsewhere.
    Deleted,
    Busy,
    /// Something typed was refused.
    Input,
    /// The notebook cannot be read or written now.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
    /// The field the store named, when it named one.
    pub field: Option<String>,
}

impl Failure {
    fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            field: None,
        }
    }

    fn input(field: &str, message: &str) -> Self {
        Self {
            field: Some(field.into()),
            ..Self::new(FailureKind::Input, message)
        }
    }
}

/// Messages are the store's, which name the field and never quote unchecked text, or fixed ones.
impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        let gone = "Mục này đã bị xoá ở nơi khác.";
        match error.kind {
            ErrorKind::Conflict => match error.current {
                Some(current) => {
                    let (Current::Constraint(ConstraintVersion { version, .. })
                    | Current::Thesis(ThesisVersion { version, .. })
                    | Current::Lesson(LessonVersion { version, .. })) = &*current;
                    let message = format!("Mục này vừa được sửa ở nơi khác (đang là bản {version}).");
                    Self::new(FailureKind::Conflict(current), message)
                }
                // A thesis deleted elsewhere is a conflict with nothing current.
                None => Self::new(FailureKind::Deleted, gone),
            },
            ErrorKind::Deleted | ErrorKind::NotFound => Self::new(FailureKind::Deleted, gone),
            ErrorKind::Busy => Self::new(
                FailureKind::Busy,
                "Kho memory đang bận (cửa sổ OpenTrading khác đang ghi). Thử lại.",
            ),
            ErrorKind::AliasTaken => Self::input("bí danh", &error.message),
            ErrorKind::Invalid | ErrorKind::Limit | ErrorKind::Secret => {
                let field = ot_base::re!("«([^»]+)»")
                    .captures(&error.message)
                    .map(|m| m[1].to_owned());
                Self {
                    field,
                    ..Self::new(FailureKind::Input, error.message)
                }
            }
            _ => Self::new(FailureKind::Unavailable, error.message),
        }
    }
}

/// What a form learns about a typed name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lookup {
    pub found: Option<Subject>,
    pub thesis: Option<ThesisVersion>,
    /// `found` had a thesis that was deleted: its last version, so the rewrite says "bản trước đã xoá".
    pub deleted_up_to: Option<i64>,
    /// Not found, but the name was once this subject's (a renamed ticker): its name now, and since when.
    pub retired: Option<(i64, String, String)>,
}

/// Where a saved entry is, and what the user is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    pub id: i64,
    pub version: Option<i64>,
    pub message: String,
}

fn saved_line(version: Option<i64>, at: &str, source: Source) -> String {
    let version = version.map(|v| format!("Bản {v} · ")).unwrap_or_default();
    let source = match source {
        Source::Manual => "tự ghi",
        Source::Card => "từ thẻ gợi ý",
        Source::InvestorImport => "nhập từ INVESTOR.md",
    };
    format!("{version}lưu {} · nguồn: {source}", format_date(at))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_owned()
}

fn name_in(subjects: &[Subject], id: i64) -> String {
    subjects
        .iter()
        .find(|s| s.id == id)
        .map_or_else(|| format!("#{id}"), |s| s.display.clone())
}

fn entries(r: &Reader) -> Result<Vec<Entry>, StoreError> {
    let mut out = Vec::new();
    let lines = |parts: Vec<Option<String>>, saved: String| {
        let body: Vec<String> = parts.into_iter().flatten().collect();
        format!("{}\n{saved}", body.join("\n"))
    };
    let labelled = |label: &str, value: &Option<String>| value.as_ref().map(|v| format!("{label}: {v}"));
    let day =
        |label: &str, value: &Option<String>| value.as_ref().map(|v| format!("{label}: {}", format_date(v)));
    for (group, kind) in [
        (Group::Constraint, ConstraintKind::Constraint),
        (Group::Style, ConstraintKind::Style),
    ] {
        for c in r.constraints(kind)? {
            out.push(Entry {
                group,
                id: c.id,
                version: Some(c.version),
                title: first_line(&c.text),
                detail: lines(
                    vec![Some(c.text.clone())],
                    saved_line(Some(c.version), &c.created_at, c.source),
                ),
                state: None,
                created_at: c.created_at,
                text: Some(c.text),
            });
        }
    }
    let subjects = r.subjects()?;
    let name = |id: i64| name_in(&subjects, id);
    for s in &subjects {
        let Some(t) = r.thesis(s.id)? else { continue };
        let state = state_label(s.thesis_state.as_str());
        let conditions: Vec<String> = t
            .conditions
            .iter()
            .enumerate()
            .map(|(i, c)| format!("  ({}) {c}", i + 1))
            .collect();
        let aliases: Vec<&str> = s
            .aliases
            .iter()
            .filter(|a| a.retired_at.is_none())
            .map(|a| a.alias.as_str())
            .collect();
        let parts = vec![
            Some(format!("Trạng thái: {state}")),
            Some(format!("Luận điểm: {}", t.text)),
            (!conditions.is_empty()).then(|| format!("Sai nếu:\n{}", conditions.join("\n"))),
            day("Hạn xem lại", &t.review_by),
            labelled("Chi tiết", &t.detail),
            s.sector_id.map(|id| format!("Ngành: {}", name(id))),
            Some(format!("Bí danh: {}", aliases.join(", "))),
        ];
        out.push(Entry {
            group: Group::Thesis,
            id: s.id,
            version: Some(t.version),
            title: s.display.clone(),
            detail: lines(parts, saved_line(Some(t.version), &t.valid_from, t.source)),
            state: Some(state),
            created_at: t.valid_from,
            text: None,
        });
    }
    for l in r.lessons()? {
        let subjects: Vec<String> = l.applies_to.iter().map(|id| name(*id)).collect();
        let parts = vec![
            Some(format!("Tiêu đề: {}", l.title)),
            Some(format!("Tóm tắt: {}", l.summary)),
            (!subjects.is_empty()).then(|| format!("Áp dụng cho: {}", subjects.join(", "))),
            labelled("Ngoại lệ", &l.exceptions),
            labelled("Chi tiết", &l.detail),
            (!l.tags.is_empty()).then(|| format!("Tag: {}", l.tags.join(", "))),
        ];
        out.push(Entry {
            group: Group::Lesson,
            id: l.id,
            version: Some(l.version),
            title: l.title.clone(),
            detail: lines(parts, saved_line(Some(l.version), &l.created_at, l.source)),
            state: None,
            created_at: l.created_at,
            text: Some(l.title),
        });
    }
    for d in r.decisions()? {
        let parts = vec![
            Some(format!("Mã: {}", name(d.subject_id))),
            Some(format!("Hành động: {}", d.action)),
            Some(format!("Lý do: {}", d.reason)),
            labelled("Kỳ vọng", &d.expectation),
            d.confidence.map(|c| format!("Độ tin: {}", c.as_str())),
            day("Xem lại ngày", &d.review_on),
            labelled("Đổi ý khi", &d.change_mind),
            d.basis.map(|b| {
                format!(
                    "Dựa trên luận điểm bản {}{}",
                    b.version,
                    if b.deleted { " (đã xoá)" } else { "" }
                )
            }),
        ];
        let saved = saved_line(None, &d.created_at, d.source)
            + "\nQuyết định chỉ nằm trên máy này; không bao giờ được gửi cho model.";
        out.push(Entry {
            group: Group::Decision,
            id: d.id,
            version: None,
            title: format!("D{} {}", d.id, first_line(&d.action)),
            detail: lines(parts, saved),
            state: None,
            created_at: d.created_at,
            text: None,
        });
    }
    Ok(out)
}

fn describe(r: &Reader, found: Subject) -> Result<Lookup, StoreError> {
    let thesis = r.thesis(found.id)?;
    let deleted_up_to = Some(found.last_version).filter(|v| thesis.is_none() && *v > 0);
    Ok(Lookup {
        found: Some(found),
        thesis,
        deleted_up_to,
        retired: None,
    })
}

/// A ticker's code is stored in capitals ("hpg" is HPG).
fn typed_alias(kind: SubjectKind, alias: &str) -> String {
    if kind == SubjectKind::Ticker {
        alias_key(alias)
    } else {
        alias.trim().to_owned()
    }
}

fn create(w: &Writer, kind: SubjectKind, alias: &str) -> Result<i64, StoreError> {
    w.create_subject(&SubjectInput {
        kind,
        alias: typed_alias(kind, alias),
        sector_id: None,
        uppercase_only: false,
    })
}

/// The main alias goes in last: the store shows a subject by the name added last, so "FPT" (not "FPT Corp") is
/// its name.
fn subject_id(w: &Writer, choice: &SubjectChoice) -> Result<i64, StoreError> {
    let s: &NewSubject = match choice {
        SubjectChoice::Known(id) => return Ok(*id),
        SubjectChoice::New(s) => s,
    };
    let sector_id = match &s.sector {
        None => None,
        Some(SubjectRef::Known { id, .. }) => Some(*id),
        Some(SubjectRef::New { name, .. }) => Some(create(w, SubjectKind::Sector, name)?),
    };
    let main = typed_alias(s.kind, &s.alias);
    let others = s
        .other_aliases
        .iter()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty() && alias_key(a) != alias_key(&main));
    let aliases: Vec<String> = others.chain([main.clone()]).collect();
    let id = w.create_subject(&SubjectInput {
        kind: s.kind,
        alias: aliases[0].clone(),
        sector_id: sector_id.filter(|_| s.kind == SubjectKind::Ticker),
        uppercase_only: s.uppercase_only,
    })?;
    for alias in &aliases[1..] {
        w.add_alias(id, alias)?;
    }
    Ok(id)
}

fn display(r: &Reader, id: i64) -> Result<String, StoreError> {
    Ok(r.subject(id)?.map_or_else(|| format!("#{id}"), |s| s.display))
}

impl Notebook {
    /// Why the notebook cannot be used now.
    fn unavailable(&self) -> Option<String> {
        let state = self.state();
        if state.closed {
            return Some("Sổ ghi nhớ đã tắt.".into());
        }
        state
            .problem
            .as_ref()
            .map(|e| format!("Sổ ghi nhớ chưa mở được: {e}"))
    }

    fn reading<T>(&self, read: impl FnOnce(&Reader) -> Result<T, StoreError>) -> Result<T, String> {
        let store = self.state().store.clone();
        let store = store.ok_or_else(|| self.unavailable().unwrap_or_default())?;
        store.read(read).map_err(|e| e.message)
    }

    fn writing<T>(&self, write: impl FnOnce(&Writer) -> Result<T, StoreError>) -> Result<T, Failure> {
        let store = self.state().store.clone();
        let off = || {
            Failure::new(
                FailureKind::Unavailable,
                format!("{} Chưa lưu.", self.unavailable().unwrap_or_default()),
            )
        };
        Ok(store.ok_or_else(off)?.write(write)?)
    }

    pub fn entries(&self) -> Result<Vec<Entry>, String> {
        self.reading(entries)
    }

    /// Characters of a kind's active entries, without the one being edited.
    pub fn active_chars(&self, kind: ConstraintKind, except: Option<i64>) -> Result<usize, String> {
        let others = self
            .reading(|r| r.constraints(kind))?
            .into_iter()
            .filter(|c| Some(c.id) != except);
        Ok(others.map(|c| count_chars(&c.text)).sum())
    }

    pub fn sectors(&self) -> Result<Vec<Subject>, String> {
        Ok(self
            .reading(|r| r.subjects())?
            .into_iter()
            .filter(|s| s.kind == SubjectKind::Sector)
            .collect())
    }

    pub fn lookup(&self, alias: &str) -> Result<Lookup, String> {
        let key = alias_key(alias);
        self.reading(|r| {
            if key.is_empty() {
                return Ok(Lookup::default());
            }
            if let Some(found) = r.subject_by_alias(alias)? {
                return describe(r, found);
            }
            let retired = r.subjects()?.into_iter().find_map(|s| {
                let old = s
                    .aliases
                    .iter()
                    .find(|a| a.retired_at.is_some() && alias_key(&a.alias) == key)?;
                Some((s.id, s.display.clone(), old.retired_at.clone()?))
            });
            Ok(Lookup {
                retired,
                ..Lookup::default()
            })
        })
    }

    pub fn subject(&self, id: i64) -> Result<Lookup, String> {
        self.reading(|r| {
            let found = r
                .subject(id)?
                .ok_or_else(|| StoreError::new(ErrorKind::NotFound, format!("Không có chủ đề #{id}.")))?;
            describe(r, found)
        })
    }

    pub fn constraint(&self, id: i64) -> Result<ConstraintVersion, String> {
        match self.reading(|r| r.constraint(id))? {
            Some(Stored::Live(c)) => Ok(c),
            Some(Stored::Deleted) => Err(format!("Mục #{id} đã bị xoá.")),
            None => Err(format!("Không có mục #{id}.")),
        }
    }

    /// The lesson, and how to name the subjects it applies to.
    pub fn lesson(&self, id: i64) -> Result<(LessonVersion, LessonDraft), String> {
        let (lesson, subjects) = self.reading(|r| Ok((r.lesson(id)?, r.subjects()?)))?;
        match lesson {
            Some(Stored::Live(l)) => {
                let draft = super::drafts::lesson_draft(&l, |id| name_in(&subjects, id));
                Ok((l, draft))
            }
            Some(Stored::Deleted) => Err(format!("Bài học #{id} đã bị xoá.")),
            None => Err(format!("Không có bài học #{id}.")),
        }
    }

    /// `edit`: the entry and the version the form read.
    pub fn save_constraint(
        &self,
        draft: &ConstraintDraft,
        edit: Option<Saved>,
        source: Source,
    ) -> Result<Done, Failure> {
        let kind = draft
            .kind
            .ok_or_else(|| Failure::input("ngăn", "Chọn ngăn: Ràng buộc hoặc Cách trình bày."))?;
        let saved = self.writing(|w| match edit {
            Some(at) => w.revise_constraint(at.id, at.version, &draft.text),
            None => w.add_constraint(kind, &draft.text, source),
        })?;
        let what = if kind == ConstraintKind::Constraint {
            "ràng buộc"
        } else {
            "cách trình bày"
        };
        let message = format!(
            "Đã lưu {what} #{} (bản {}). Có hiệu lực từ lượt hỏi kế tiếp.",
            saved.id, saved.version
        );
        Ok(Done {
            id: saved.id,
            version: Some(saved.version),
            message,
        })
    }

    /// `expected`: the version the form opened on, none when it opened on "no thesis".
    pub fn save_thesis(
        &self,
        subject: &SubjectChoice,
        expected: Option<i64>,
        draft: &ThesisDraft,
    ) -> Result<Done, Failure> {
        self.writing(|w| {
            let input = ThesisInput {
                text: draft.text.clone(),
                detail: draft.detail.clone(),
                conditions: draft.conditions.clone(),
                review_by: store_day("hạn xem lại", draft.review_by.as_deref())?,
            };
            let saved = w.save_thesis(subject_id(w, subject)?, expected, &input)?;
            let message = format!(
                "Đã lưu luận điểm {} bản {}.",
                display(w, saved.id)?,
                saved.version
            );
            Ok(Done {
                id: saved.id,
                version: Some(saved.version),
                message,
            })
        })
    }

    pub fn set_thesis_state(&self, subject: i64, expected: i64, state: ThesisState) -> Result<Done, Failure> {
        self.writing(|w| {
            w.set_thesis_state(subject, expected, state)?;
            let message = format!(
                "Đã đổi trạng thái luận điểm {} thành «{}».",
                display(w, subject)?,
                state_label(state.as_str())
            );
            Ok(Done {
                id: subject,
                version: Some(expected),
                message,
            })
        })
    }

    pub fn save_lesson(
        &self,
        draft: &LessonDraft,
        edit: Option<Saved>,
        source: Source,
    ) -> Result<Done, Failure> {
        let saved = self.writing(|w| {
            // The same new name twice is one subject.
            let mut made: Vec<(String, i64)> = Vec::new();
            let mut applies_to = Vec::new();
            for subject in &draft.applies_to {
                applies_to.push(match subject {
                    SubjectRef::Known { id, .. } => *id,
                    SubjectRef::New { name, kind } => {
                        let key = alias_key(name);
                        match made.iter().find(|(k, _)| *k == key) {
                            Some((_, id)) => *id,
                            None => {
                                let id = create(w, *kind, name)?;
                                made.push((key, id));
                                id
                            }
                        }
                    }
                });
            }
            let input = LessonInput {
                title: draft.title.clone(),
                summary: draft.summary.clone(),
                applies_to,
                exceptions: draft.exceptions.clone(),
                detail: draft.detail.clone(),
                tags: draft.tags.clone(),
            };
            match edit {
                Some(at) => w.revise_lesson(at.id, at.version, &input),
                None => w.add_lesson(&input, source),
            }
        })?;
        let message = format!("Đã lưu bài học #{} (bản {}).", saved.id, saved.version);
        Ok(Done {
            id: saved.id,
            version: Some(saved.version),
            message,
        })
    }

    pub fn save_decision(&self, subject: &SubjectChoice, draft: &DecisionDraft) -> Result<Done, Failure> {
        let mut name = String::new();
        let saved = self.writing(|w| {
            let subject_id = subject_id(w, subject)?;
            name = display(w, subject_id)?;
            w.add_decision(&DecisionInput {
                subject_id,
                thesis_version: draft.basis,
                action: draft.action.clone(),
                reason: draft.reason.clone(),
                expectation: draft.expectation.clone(),
                confidence: draft.confidence,
                review_on: store_day("ngày xem lại", draft.review_on.as_deref())?,
                change_mind: draft.change_mind.clone(),
            })
        });
        match (saved, draft.basis) {
            (Ok(id), basis) => {
                let rest = basis.map_or("không có luận điểm".into(), |v| {
                    format!("luận điểm {name} bản {v}")
                });
                Ok(Done {
                    id,
                    version: None,
                    message: format!("Đã ghi quyết định D{id} (căn cứ: {rest})."),
                })
            }
            // The version the form showed went away: say which, and offer the choice without a thesis.
            (Err(f), Some(basis)) if f.kind == FailureKind::Deleted => {
                let message = format!(
                    "Luận điểm {name} bản {basis} vừa bị xoá. Ghi quyết định không gắn luận điểm, hoặc huỷ."
                );
                Err(Failure::new(FailureKind::Deleted, message))
            }
            (Err(failure), _) => Err(failure),
        }
    }

    /// Deletes the version on screen, and says what that does and does not do: blocks already in a conversation
    /// are masked from the next turn; nothing is promised about the provider's copy.
    pub fn remove(&self, entry: &Entry) -> Result<String, Failure> {
        let (id, version) = (entry.id, entry.version.unwrap_or_default());
        let from_history = |what: String| {
            format!(
                "Đã xoá {what} khỏi ứng dụng. Từ lượt sau, model không còn nhận nội dung này, kể cả trong lịch sử hội thoại và khi mở lại phiên cũ. Câu trả lời trước đó của model có thể đã nhắc lại nội dung này. Bản đã gửi provider không thu hồi được."
            )
        };
        // Constraints and style only go in the system part, never in the history.
        let from_system = |kind: &str| {
            format!(
                "Đã xoá {kind} #{id} khỏi ứng dụng. Từ lượt sau, model không còn nhận {kind} này. Bản đã gửi provider không thu hồi được."
            )
        };
        let removed = self.writing(|w| {
            Ok(match entry.group {
                Group::Constraint | Group::Style => {
                    w.delete_constraint(id, version)?;
                    from_system(if entry.group == Group::Style {
                        "cách trình bày"
                    } else {
                        "ràng buộc"
                    })
                }
                Group::Thesis => {
                    let name = display(w, id)?;
                    w.delete_thesis(id, version)?;
                    from_history(format!("luận điểm {name}"))
                }
                Group::Lesson => {
                    w.delete_lesson(id, version)?;
                    from_history(format!("bài học #{id}"))
                }
                Group::Decision => {
                    w.delete_decision(id)?;
                    format!(
                        "Đã xoá quyết định D{id} khỏi ứng dụng. Quyết định chưa bao giờ được gửi cho model."
                    )
                }
            })
        });
        removed.map_err(|mut failure| {
            match failure.kind {
                FailureKind::Conflict(_) => failure.message.push_str(" Mở lại để xem bản mới."),
                FailureKind::Deleted => failure.message.push_str(" Mở lại để xem danh sách mới."),
                _ => {}
            }
            failure
        })
    }

    /// A Markdown copy in `exports/` next to the store: one file, or a folder with a file per entry. Decisions
    /// only when asked for this once: the copy may later sit where the model can read it.
    pub fn export(&self, decisions: bool, folder: bool) -> Result<PathBuf, String> {
        let entries = self.entries()?;
        let at = jiff::Timestamp::now();
        let dir = self.path.with_file_name("exports");
        let written = if folder {
            write_folder(&dir, &render_folder(&entries, decisions, at), at)
        } else {
            write_file(&dir, &render_markdown(&entries, decisions, at), at)
        };
        written.map_err(|e| format!("Không xuất được sổ ghi nhớ: {e}"))
    }
}
