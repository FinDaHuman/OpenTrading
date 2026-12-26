//! The notebook's forms. Each shows what it was opened on and writes only when the user confirms; a version
//! saved elsewhere meanwhile is shown, never overwritten, and what was typed stays until they let it go.

use super::memory::MemoryPane;
use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::notify::Level;
use crate::prompt::normalize;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::text::{paragraph, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::memory::cards::{CardDraft, CardKind, CardState};
use ot_core::memory::notebook::Notebook;
use ot_core::memory::notebook::admin::{Done, Entry, Failure, FailureKind, Group, Lookup};
use ot_core::memory::notebook::drafts::{
    ConstraintDraft, DecisionDraft, Draft, FieldChange, FieldCount, LessonDraft, NewSubject, SubjectChoice,
    SubjectRef, ThesisDraft, constraint_draft, current_draft, field_changes, field_counts, guess_kind,
    store_day, thesis_draft,
};
use ot_core::memory::notebook::topics::fold_name;
use ot_core::memory::notebook::warnings::{WarningKind, draft_warnings};
use ot_core::memory::render::{format_date, state_label};
use ot_llm::retry::group_digits;
use ot_memory::alias_key;
use ot_memory::types::{
    Confidence, ConstraintKind, Saved, Source, Subject, SubjectKind, ThesisState, ThesisVersion,
};
use ratatui::text::{Line, Span};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum FormRequest {
    Constraint(String),
    EditConstraint(i64),
    /// A sentence of a lesson that turned out to be a rule.
    FromLesson(String),
    Thesis(String),
    Lesson(String),
    EditLesson(i64),
    Decision(String),
    /// A suggestion, by its number.
    Card(String, CardDraft),
    Export,
}

const GUIDE: &str = "Không ghi giá, số liệu hiện hành hay dự báo; model lấy số mới bằng tool. Ngưỡng của bạn (tối đa 20%, Sai nếu biên gộp dưới 10%) thì được.";
const LOCAL: &str = "Nhật ký quyết định chỉ nằm trên máy này; không bao giờ được gửi cho model. Đây không phải lệnh giao dịch.";
const MAX_CONDITIONS: usize = 8;

enum Input {
    Text(Editor),
    /// Options with what they mean, and the one chosen: none until the user picks.
    Choice(Vec<(String, String)>, Option<usize>),
}

struct Field {
    id: String,
    label: String,
    input: Input,
    hint: String,
    /// Shown, not changed: the kind of an entry being edited.
    locked: bool,
}

impl Field {
    fn line(id: &str, label: &str, text: &str) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            input: Input::Text(Editor::line(text)),
            hint: String::new(),
            locked: false,
        }
    }

    fn long(id: &str, label: &str, text: &str) -> Self {
        Self {
            input: Input::Text(Editor::multi(text)),
            ..Self::line(id, label, "")
        }
    }

    fn choice(id: &str, label: &str, options: &[(&str, &str)], chosen: Option<usize>) -> Self {
        let options = options
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect();
        Self {
            input: Input::Choice(options, chosen),
            ..Self::line(id, label, "")
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    fn text(&self) -> &str {
        if let Input::Text(editor) = &self.input {
            editor.text()
        } else {
            ""
        }
    }
}

/// What a form is about, beside its fields.
enum Kind {
    Constraint {
        id: Option<i64>,
        from_lesson: bool,
        /// Characters of the other entries of each kind.
        totals: [usize; 2],
    },
    Thesis {
        alias: String,
        look: Lookup,
        sectors: Vec<Subject>,
    },
    Lesson {
        id: Option<i64>,
        /// Names already known to be subjects.
        known: HashMap<String, SubjectRef>,
    },
    Decision {
        alias: String,
        look: Lookup,
    },
    /// The code first: nothing is written about a subject nobody has seen.
    Code {
        decision: bool,
    },
    Export,
}

#[derive(Clone, Debug)]
enum Act {
    /// On to the next question, or the save.
    Go(Stage),
    /// Ours over the version saved elsewhere, after a look at the differences.
    Mine(Draft, i64),
    Theirs(Draft, i64),
    /// The entry is gone: ours becomes a new one.
    New,
    AsConstraint(String),
    Attach(Option<i64>),
    Look(Box<ThesisVersion>),
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
enum Stage {
    Warnings,
    Subjects,
    Basis,
    Changes,
    Save,
}

struct Step {
    title: String,
    lines: Vec<String>,
    /// Field by field: this side, and the user's.
    changes: Vec<FieldChange>,
    sides: (String, String),
    choices: Vec<(String, Act)>,
    /// What Enter picks.
    enter: usize,
    alarm: bool,
}

pub struct FormPane {
    kind: Kind,
    card: Option<(String, Option<String>)>,
    fields: Vec<Field>,
    /// Taken out while the kind chosen has none.
    sector: Option<Field>,
    at: usize,
    /// What it was opened with, to know whether something would be lost.
    opened: Vec<(String, String)>,
    /// The version it shows; None for a new entry.
    base: Option<(Draft, i64)>,
    step: Option<Step>,
    leaving: bool,
    error: Option<String>,
    entries: Vec<Entry>,
    /// Back to /memory when it closes.
    back: bool,
}

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn some(text: &str) -> Option<String> {
    Some(text.trim())
        .filter(|t| !t.is_empty())
        .map(|_| text.to_owned())
}

fn count(n: usize) -> String {
    group_digits(n as f64).replace(',', ".")
}

const CONSTRAINT_OPTIONS: [(&str, &str); 2] = [
    (
        "Ràng buộc",
        "điều bạn không bao giờ muốn vi phạm; luôn gửi cho model, không bao giờ cắt",
    ),
    ("Cách trình bày", "bạn muốn câu trả lời trông thế nào"),
];

impl App {
    /// `/nho`, `/luandiem`, `/baihoc`, `/quyetdinh`. False: it did not open, and what was typed must stay.
    pub fn notebook_command(&mut self, name: &str, args: &str) -> bool {
        let arg = args.trim().to_owned();
        let request = match name {
            "nho" => FormRequest::Constraint(arg),
            "luandiem" => FormRequest::Thesis(arg),
            "baihoc" => FormRequest::Lesson(arg),
            _ => FormRequest::Decision(arg),
        };
        if self.rt.memory().is_none() {
            let text = format!(
                "Sổ ghi nhớ đang tắt; /{name} chưa lưu gì. Bật trong /config (mục Memory → Sổ ghi nhớ) rồi gõ lại."
            );
            self.warn(text.clone());
            let (ui, home) = (self.ui.clone(), self.rt.harness.home.clone());
            tokio::spawn(async move {
                if let Some(count) = ot_core::memory::stored::constraint_count(&home)
                    .await
                    .filter(|n| *n > 0)
                {
                    ui.tell(move |app| {
                        // Only while nothing newer was said.
                        if app.notes.current().is_some_and(|n| n.text == text) {
                            app.warn(format!(
                                "{text}\n{}",
                                ot_core::memory::binding::still_apply_line(count)
                            ));
                        }
                    });
                }
            });
            return false;
        }
        FormPane::open(self, request, false)
    }

    /// A rule that is the user's own words of this turn, saved as its form would save it. One the model wrote
    /// may carry what a page planted: it waits for the form.
    pub fn save_card_now(&self, card: &CardDraft) -> Option<(CardKind, i64)> {
        let (CardKind::Constraint | CardKind::Style, Some(true), Some(_), Some(text)) =
            (card.kind, card.verbatim, &card.quote, &card.text)
        else {
            return None;
        };
        let kind = if card.kind == CardKind::Style {
            ConstraintKind::Style
        } else {
            ConstraintKind::Constraint
        };
        let draft = ConstraintDraft {
            kind: Some(kind),
            text: text.clone(),
        };
        let done = self
            .rt
            .memory()?
            .save_constraint(&draft, None, Source::Card)
            .ok()?;
        Some((card.kind, done.id))
    }
}

impl FormPane {
    /// False, with the reason said, when the notebook cannot be read: an empty form in place of the stored
    /// version would invite writing over it.
    pub fn open(app: &mut App, request: FormRequest, back: bool) -> bool {
        let Some(memory) = app.rt.memory() else {
            app.warn("Sổ ghi nhớ đang tắt. Bật trong /config (mục Memory → Sổ ghi nhớ).");
            return false;
        };
        match Self::make(&memory, request, back) {
            Ok(mut form) => {
                form.opened = form.state();
                if matches!(
                    form.kind,
                    Kind::Constraint {
                        from_lesson: true,
                        ..
                    }
                ) {
                    // The sentence came from a lesson that is not saved: leaving must ask.
                    form.opened.clear();
                }
                app.open(form);
                true
            }
            Err(why) => {
                app.fail(why);
                false
            }
        }
    }

    fn make(memory: &Notebook, request: FormRequest, back: bool) -> Result<Self, String> {
        let entries = memory.entries()?;
        let mut form = Self {
            kind: Kind::Export,
            card: None,
            fields: Vec::new(),
            sector: None,
            at: 0,
            opened: Vec::new(),
            base: None,
            step: None,
            leaving: false,
            error: None,
            entries,
            back,
        };
        match request {
            FormRequest::Constraint(text) => form.constraint(memory, None, &text, None, false)?,
            FormRequest::FromLesson(text) => form.constraint(memory, None, &text, Some(0), true)?,
            FormRequest::EditConstraint(id) => {
                let stored = memory.constraint(id)?;
                form.base = Some((Draft::Constraint(constraint_draft(&stored)), stored.version));
                form.constraint(
                    memory,
                    Some(id),
                    &stored.text,
                    Some(usize::from(stored.kind == ConstraintKind::Style)),
                    false,
                )?;
            }
            FormRequest::Lesson(title) => form.lesson(None, &title, ""),
            FormRequest::EditLesson(id) => {
                let (stored, draft) = memory.lesson(id)?;
                form.lesson(Some(id), "", "");
                form.load(Draft::Lesson(draft), stored.version);
            }
            FormRequest::Card(id, card) => {
                let text = |t: &Option<String>| t.clone().unwrap_or_default();
                if card.kind == CardKind::Lesson {
                    form.lesson(None, &text(&card.title), &text(&card.summary));
                } else {
                    // Which of the two it is, the user picks.
                    form.constraint(memory, None, &text(&card.text), None, false)?;
                }
                form.card = Some((id, card.quote));
            }
            FormRequest::Thesis(alias) if alias.is_empty() => form.code(false),
            FormRequest::Decision(alias) if alias.is_empty() => form.code(true),
            FormRequest::Thesis(alias) => form.thesis(memory, alias)?,
            FormRequest::Decision(alias) => form.decision(memory, alias)?,
            FormRequest::Export => {
                form.fields = vec![
                    Field::choice(
                        "decisions",
                        "Kèm nhật ký quyết định",
                        &[("Không", ""), ("Có", "")],
                        Some(0),
                    ),
                    Field::choice(
                        "folder",
                        "Dạng",
                        &[("Một file", ""), ("Thư mục theo loại", "")],
                        Some(0),
                    ),
                ];
            }
        }
        Ok(form)
    }

    fn constraint(
        &mut self,
        memory: &Notebook,
        id: Option<i64>,
        text: &str,
        kind: Option<usize>,
        from_lesson: bool,
    ) -> Result<(), String> {
        let mut choice = Field::choice("kind", "Ngăn", &CONSTRAINT_OPTIONS, kind);
        choice.locked = id.is_some();
        self.fields = vec![Field::line("text", "Văn bản", text), choice];
        self.kind = Kind::Constraint {
            id,
            from_lesson,
            totals: [
                memory.active_chars(ConstraintKind::Constraint, id)?,
                memory.active_chars(ConstraintKind::Style, id)?,
            ],
        };
        Ok(())
    }

    fn lesson(&mut self, id: Option<i64>, title: &str, summary: &str) {
        self.kind = Kind::Lesson {
            id,
            known: HashMap::new(),
        };
        self.fields = vec![
            Field::line("title", "Tiêu đề", title),
            Field::line("summary", "Tóm tắt", summary),
            Field::line("appliesTo", "Áp dụng cho", "").hint("tên mã hoặc ngành, cách nhau bằng dấu phẩy"),
            Field::line("exceptions", "Ngoại lệ", ""),
            Field::long("detail", "Chi tiết", ""),
            Field::line("tags", "Tag", "").hint("cách nhau bằng dấu phẩy"),
        ];
    }

    fn code(&mut self, decision: bool) {
        self.kind = Kind::Code { decision };
        self.fields = vec![Field::line("code", "Mã hoặc tên chủ đề", "")];
    }

    fn thesis(&mut self, memory: &Notebook, alias: String) -> Result<(), String> {
        let look = memory.lookup(&alias)?;
        let sectors = memory.sectors()?;
        if look.found.is_none() {
            let names: Vec<&str> = sectors.iter().map(|s| s.display.as_str()).collect();
            let hint = if names.is_empty() {
                "Chưa có ngành nào; gõ tên để tạo".into()
            } else {
                format!("Có sẵn: {}; tên khác thì tạo ngành mới", names.join(", "))
            };
            self.fields = vec![
                Field::choice(
                    "skind",
                    "Loại",
                    &[("mã", ""), ("ngành", ""), ("thị trường", "")],
                    Some(0),
                ),
                Field::line("sector", "Ngành", "").hint(hint),
                Field::line("others", "Bí danh khác", "").hint("cách nhau bằng dấu phẩy"),
                Field::choice(
                    "upper",
                    "Chỉ khớp khi viết hoa",
                    &[("Không", ""), ("Có", "")],
                    Some(0),
                ),
            ];
        }
        let stored = look.thesis.clone();
        self.kind = Kind::Thesis { alias, look, sectors };
        self.fields.extend([
            Field::line("text", "Văn bản", ""),
            condition(0, ""),
            Field::line("reviewBy", "Hạn xem lại", "").hint("DD/MM/YYYY"),
            Field::long("detail", "Chi tiết", ""),
        ]);
        if let Some(thesis) = stored {
            self.load(Draft::Thesis(thesis_draft(&thesis)), thesis.version);
        }
        Ok(())
    }

    /// Only a ticker belongs to a sector: the field goes for the other kinds, and comes back as it was.
    fn sector_for_tickers(&mut self) {
        let Some(ticker) = self.picked("skind").map(|kind| kind == 0) else {
            return;
        };
        match self.fields.iter().position(|f| f.id == "sector") {
            Some(at) if !ticker => self.sector = Some(self.fields.remove(at)),
            None if ticker => {
                let after = self
                    .fields
                    .iter()
                    .position(|f| f.id == "skind")
                    .map_or(0, |i| i + 1);
                self.fields.extend(self.sector.take());
                self.fields[after..].rotate_right(1);
            }
            _ => {}
        }
    }

    fn decision(&mut self, memory: &Notebook, alias: String) -> Result<(), String> {
        let look = memory.lookup(&alias)?;
        self.fields = vec![
            Field::line("action", "Việc", ""),
            Field::long("reason", "Lý do", ""),
            Field::long("expectation", "Kỳ vọng", ""),
            Field::choice(
                "confidence",
                "Mức tự tin",
                &[("thấp", ""), ("vừa", ""), ("cao", "")],
                None,
            ),
            Field::line("reviewOn", "Ngày xem lại", "").hint("DD/MM/YYYY"),
            Field::long("changeMind", "Điều gì làm đổi ý", ""),
        ];
        if let Some(thesis) = &look.thesis {
            self.fields.push(basis_field(thesis.version));
        }
        self.kind = Kind::Decision { alias, look };
        Ok(())
    }

    /// Puts a stored version into the fields.
    fn load(&mut self, draft: Draft, version: i64) {
        let blank = |t: &Option<String>| t.clone().unwrap_or_default();
        match &draft {
            Draft::Constraint(d) => {
                self.set("text", &d.text);
                self.pick("kind", d.kind.map(|k| usize::from(k == ConstraintKind::Style)));
            }
            Draft::Thesis(d) => {
                self.set("text", &d.text);
                self.set("reviewBy", &blank(&d.review_by));
                self.set("detail", &blank(&d.detail));
                self.fields.retain(|f| !f.id.starts_with("conditions."));
                let at = self.fields.iter().position(|f| f.id == "reviewBy").unwrap_or(0);
                let rows = if d.conditions.is_empty() {
                    vec![String::new()]
                } else {
                    d.conditions.clone()
                };
                self.fields
                    .splice(at..at, rows.iter().enumerate().map(|(i, c)| condition(i, c)));
            }
            Draft::Lesson(d) => {
                self.set("title", &d.title);
                self.set("summary", &d.summary);
                self.set(
                    "appliesTo",
                    &d.applies_to
                        .iter()
                        .map(SubjectRef::name)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                self.set("exceptions", &blank(&d.exceptions));
                self.set("detail", &blank(&d.detail));
                self.set("tags", &d.tags.join(", "));
                if let Kind::Lesson { known, .. } = &mut self.kind {
                    known.extend(d.applies_to.iter().map(|r| (fold_name(r.name()), r.clone())));
                }
            }
            Draft::Decision(_) => {}
        }
        self.base = Some((draft, version));
        self.at = self.at.min(self.stops() - 1);
    }

    fn field(&self, id: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.id == id)
    }

    fn get(&self, id: &str) -> &str {
        self.field(id).map_or("", Field::text)
    }

    fn picked(&self, id: &str) -> Option<usize> {
        if let Input::Choice(_, chosen) = &self.field(id)?.input {
            *chosen
        } else {
            None
        }
    }

    fn set(&mut self, id: &str, text: &str) {
        if let Some(Field {
            input: Input::Text(editor),
            ..
        }) = self.fields.iter_mut().find(|f| f.id == id)
        {
            editor.set(text);
        }
    }

    fn pick(&mut self, id: &str, to: Option<usize>) {
        if let Some(Field {
            input: Input::Choice(_, chosen),
            ..
        }) = self.fields.iter_mut().find(|f| f.id == id)
        {
            *chosen = to;
        }
    }

    fn state(&self) -> Vec<(String, String)> {
        let value = |f: &Field| match &f.input {
            Input::Text(editor) => editor.text().to_owned(),
            Input::Choice(_, chosen) => format!("{chosen:?}"),
        };
        self.fields
            .iter()
            .map(|f| (f.id.clone(), value(f)))
            .filter(|(id, v)| !(id.starts_with("conditions.") && v.is_empty()))
            .collect()
    }

    fn is_changed(&self) -> bool {
        !matches!(self.kind, Kind::Export) && self.state() != self.opened
    }

    /// `all`: also conditions left blank, so that counts fall on their fields.
    fn draft(&self, all: bool) -> Option<Draft> {
        Some(match &self.kind {
            Kind::Constraint { .. } => Draft::Constraint(ConstraintDraft {
                kind: self.picked("kind").map(|k| {
                    if k == 1 {
                        ConstraintKind::Style
                    } else {
                        ConstraintKind::Constraint
                    }
                }),
                text: self.get("text").to_owned(),
            }),
            Kind::Thesis { .. } => Draft::Thesis(ThesisDraft {
                text: self.get("text").to_owned(),
                detail: some(self.get("detail")),
                conditions: self
                    .fields
                    .iter()
                    .filter(|f| f.id.starts_with("conditions."))
                    .map(|f| f.text().to_owned())
                    .filter(|c| all || !c.trim().is_empty())
                    .collect(),
                review_by: some(self.get("reviewBy").trim()),
            }),
            Kind::Lesson { known, .. } => {
                let of = |name: String| {
                    known
                        .get(&fold_name(&name))
                        .cloned()
                        .unwrap_or_else(|| SubjectRef::New {
                            kind: guess_kind(&name),
                            name,
                        })
                };
                Draft::Lesson(LessonDraft {
                    title: self.get("title").to_owned(),
                    summary: self.get("summary").to_owned(),
                    applies_to: list(self.get("appliesTo")).into_iter().map(of).collect(),
                    exceptions: some(self.get("exceptions")),
                    detail: some(self.get("detail")),
                    tags: list(self.get("tags")),
                })
            }
            Kind::Decision { look, .. } => Draft::Decision(DecisionDraft {
                action: self.get("action").to_owned(),
                reason: self.get("reason").to_owned(),
                expectation: some(self.get("expectation")),
                confidence: self
                    .picked("confidence")
                    .map(|c| [Confidence::Low, Confidence::Medium, Confidence::High][c]),
                review_on: some(self.get("reviewOn").trim()),
                change_mind: some(self.get("changeMind")),
                basis: look
                    .thesis
                    .as_ref()
                    .filter(|_| self.picked("basis") == Some(0))
                    .map(|t| t.version),
            }),
            Kind::Code { .. } | Kind::Export => return None,
        })
    }

    fn counts(&self) -> Vec<FieldCount> {
        let Some(draft) = self.draft(true) else {
            return Vec::new();
        };
        let active = match (&self.kind, self.picked("kind")) {
            (Kind::Constraint { totals, .. }, Some(k)) => Some(totals[k]),
            _ => None,
        };
        field_counts(&draft, active)
    }

    fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for c in self.counts().into_iter().filter(|c| c.over) {
            out.push(if c.field == "total" {
                let name = if self.picked("kind") == Some(1) {
                    "cách trình bày"
                } else {
                    "ràng buộc"
                };
                format!(
                    "Vượt tổng {} ký tự cho {name}. Rút gọn hoặc xoá bớt {name} cũ trong /memory.",
                    count(c.max)
                )
            } else if c.field.ends_with("Count") || c.field == "conditions" {
                format!("«{}» là {}, vượt giới hạn {}.", c.label, c.count, c.max)
            } else {
                format!(
                    "«{}» dài {} ký tự, vượt giới hạn {}.",
                    c.label,
                    count(c.count),
                    count(c.max)
                )
            });
        }
        for (id, label) in [("reviewBy", "Hạn xem lại"), ("reviewOn", "Ngày xem lại")] {
            out.extend(store_day(label, Some(self.get(id))).err().map(|e| e.message));
        }
        out
    }

    fn edited(&self) -> Option<(Group, i64)> {
        match &self.kind {
            Kind::Constraint { id: Some(id), .. } => Some((
                if self.picked("kind") == Some(1) {
                    Group::Style
                } else {
                    Group::Constraint
                },
                *id,
            )),
            Kind::Lesson { id: Some(id), .. } => Some((Group::Lesson, *id)),
            _ => None,
        }
    }

    fn can_save(&self) -> bool {
        let filled = |ids: &[&str]| ids.iter().all(|id| !self.get(id).trim().is_empty());
        let complete = match &self.kind {
            Kind::Constraint { .. } => filled(&["text"]) && self.picked("kind").is_some(),
            Kind::Thesis { .. } => filled(&["text"]),
            Kind::Lesson { .. } => filled(&["title", "summary"]),
            Kind::Decision { .. } => filled(&["action", "reason"]),
            Kind::Code { .. } => filled(&["code"]),
            Kind::Export => true,
        };
        complete && self.problems().is_empty()
    }

    fn subject(&self) -> SubjectChoice {
        let (Kind::Thesis { alias, look, .. } | Kind::Decision { alias, look }) = &self.kind else {
            return SubjectChoice::Known(0);
        };
        if let Some(found) = &look.found {
            return SubjectChoice::Known(found.id);
        }
        let kind = [SubjectKind::Ticker, SubjectKind::Sector, SubjectKind::Market]
            [self.picked("skind").unwrap_or(0)];
        let sector = Some(self.get("sector").trim())
            .filter(|s| !s.is_empty() && kind == SubjectKind::Ticker)
            .map(|name| {
                let known = if let Kind::Thesis { sectors, .. } = &self.kind {
                    sectors.iter().find(|s| fold_name(&s.display) == fold_name(name))
                } else {
                    None
                };
                known.map_or_else(
                    || SubjectRef::New {
                        name: name.to_owned(),
                        kind: SubjectKind::Sector,
                    },
                    |s| SubjectRef::Known {
                        id: s.id,
                        display: s.display.clone(),
                    },
                )
            });
        SubjectChoice::New(NewSubject {
            kind,
            alias: alias.clone(),
            sector,
            other_aliases: list(self.get("others")),
            uppercase_only: self.picked("upper") == Some(1),
        })
    }

    /// The subject's name: as stored, or as it will be.
    fn display(&self) -> String {
        let (Kind::Thesis { alias, look, .. } | Kind::Decision { alias, look }) = &self.kind else {
            return String::new();
        };
        match &look.found {
            Some(found) => found.display.clone(),
            None if self.picked("skind").unwrap_or(0) == 0 => alias_key(alias),
            None => alias.trim().to_owned(),
        }
    }

    // ---- confirming

    fn go(&mut self, app: &mut App, memory: &Arc<Notebook>, stage: Stage) -> Flow {
        let Some(draft) = self.draft(false) else {
            return Flow::Stay;
        };
        let step = |title: String, choices: Vec<(String, Act)>| Step {
            title,
            lines: Vec::new(),
            changes: Vec::new(),
            sides: Default::default(),
            choices,
            enter: 0,
            alarm: false,
        };
        let back = || ("Sửa tiếp".to_owned(), Act::Back);
        if stage == Stage::Warnings {
            let warnings = draft_warnings(&draft, &self.entries, self.edited());
            if !warnings.is_empty() {
                let mut lines: Vec<String> = Vec::new();
                for w in &warnings {
                    if !lines.contains(&w.message) {
                        lines.push(w.message.clone());
                    }
                }
                let mut choices = Vec::new();
                // A rule kept as a lesson would stop being always applied.
                let rule = warnings.iter().find(|w| w.kind == WarningKind::HardRule);
                if let Some(rule) = rule.filter(|_| matches!(self.kind, Kind::Lesson { .. })) {
                    let text = self
                        .get(if rule.field == "summary" {
                            "summary"
                        } else {
                            "title"
                        })
                        .trim()
                        .to_owned();
                    choices.push((
                        "Lưu thành ràng buộc (chỉ giữ câu này)".to_owned(),
                        Act::AsConstraint(text),
                    ));
                }
                let enter = choices.len();
                let anyway = if enter > 0 {
                    "Vẫn lưu bài học"
                } else {
                    "Vẫn lưu"
                };
                choices.extend([(anyway.to_owned(), Act::Go(Stage::Subjects)), back()]);
                self.step = Some(Step {
                    lines,
                    enter,
                    ..step("Trước khi lưu:".into(), choices)
                });
                return Flow::Stay;
            }
        }
        if stage <= Stage::Subjects
            && let Kind::Lesson { known, .. } = &mut self.kind
            && let Draft::Lesson(lesson) = &draft
        {
            let mut unknown = Vec::new();
            for r in &lesson.applies_to {
                let SubjectRef::New { name, .. } = r else {
                    continue;
                };
                match memory.lookup(name) {
                    Ok(Lookup { found: Some(s), .. }) => {
                        known.insert(
                            fold_name(name),
                            SubjectRef::Known {
                                id: s.id,
                                display: s.display,
                            },
                        );
                    }
                    Ok(_) => unknown.push(name.clone()),
                    Err(why) => {
                        self.error = Some(why);
                        return Flow::Stay;
                    }
                }
            }
            if !unknown.is_empty() {
                let is_sector = |n: &String| guess_kind(n) == SubjectKind::Sector;
                let title = if unknown.iter().all(is_sector) {
                    let names = unknown
                        .iter()
                        .map(|n| format!("«{n}»"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("Chưa có chủ đề {names}. Tạo chủ đề ngành {names}?")
                } else {
                    let names = unknown
                        .iter()
                        .map(|n| format!("«{n}» ({})", if is_sector(n) { "ngành" } else { "mã" }));
                    format!(
                        "Chưa có chủ đề {}. Tạo các chủ đề này?",
                        names.collect::<Vec<_>>().join(", ")
                    )
                };
                self.step = Some(step(title, vec![("Tạo".into(), Act::Go(Stage::Basis)), back()]));
                return Flow::Stay;
            }
            return self.go(app, memory, Stage::Basis);
        }
        if stage <= Stage::Basis
            && let Draft::Decision(DecisionDraft {
                basis: Some(seen), ..
            }) = draft
            && let Kind::Decision { look, .. } = &self.kind
            && let Some(found) = &look.found
        {
            // A decision rests on the version the user saw, never on one saved since.
            let now = match memory.subject(found.id) {
                Ok(now) => now.thesis,
                Err(why) => {
                    self.error = Some(why);
                    return Flow::Stay;
                }
            };
            let name = self.display();
            match now {
                None => {
                    self.step = Some(Self::basis_gone(&name, seen));
                    return Flow::Stay;
                }
                Some(now) if now.version != seen => {
                    let new = now.version;
                    self.step = Some(Step {
                        alarm: true,
                        ..step(
                            format!(
                                "Luận điểm {name} vừa có bản {new} (bạn đang xem bản {seen}). Gắn quyết định với:"
                            ),
                            vec![
                                (format!("Bản {seen}, bản bạn đã xem"), Act::Attach(Some(seen))),
                                (format!("Xem bản {new} trước"), Act::Look(Box::new(now))),
                                ("Huỷ".into(), Act::Back),
                            ],
                        )
                    });
                    return Flow::Stay;
                }
                Some(_) => {}
            }
        }
        if stage <= Stage::Changes
            && let Some((before, version)) = &self.base
        {
            let changes = field_changes(before, &self.draft(false).unwrap_or(draft));
            if changes.is_empty() {
                self.error = Some(format!("Chưa có thay đổi nào so với bản {version}."));
                return Flow::Stay;
            }
            self.step = Some(Step {
                changes,
                sides: (format!("bản {version}"), "bản mới".into()),
                ..step(
                    format!("Chỗ khác nhau so với bản {version}:"),
                    vec![("Xác nhận lưu".into(), Act::Go(Stage::Save)), back()],
                )
            });
            return Flow::Stay;
        }
        self.save(app, memory)
    }

    fn basis_gone(name: &str, version: i64) -> Step {
        Step {
            title: format!(
                "Luận điểm {name} bản {version} vừa bị xoá. Ghi quyết định không gắn luận điểm, hoặc huỷ."
            ),
            lines: Vec::new(),
            changes: Vec::new(),
            sides: Default::default(),
            choices: vec![
                ("Ghi không gắn luận điểm".into(), Act::Attach(None)),
                ("Huỷ".into(), Act::Back),
            ],
            enter: 0,
            alarm: true,
        }
    }

    fn save(&mut self, app: &mut App, memory: &Arc<Notebook>) -> Flow {
        let Some(draft) = self.draft(false) else {
            return Flow::Stay;
        };
        let source = if self.card.is_some() {
            Source::Card
        } else {
            Source::Manual
        };
        let edit = self
            .edited()
            .zip(self.base.as_ref())
            .map(|((_, id), (_, version))| Saved {
                id,
                version: *version,
            });
        let result = match &draft {
            Draft::Constraint(d) => memory.save_constraint(d, edit, source),
            Draft::Thesis(d) => memory.save_thesis(&self.subject(), self.base.as_ref().map(|b| b.1), d),
            Draft::Lesson(d) => memory.save_lesson(d, edit, source),
            Draft::Decision(d) => memory.save_decision(&self.subject(), d),
        };
        match result {
            Ok(Done { id, message, .. }) => {
                if let Some((card, _)) = &self.card {
                    let kind = match &draft {
                        Draft::Lesson(_) => CardKind::Lesson,
                        Draft::Constraint(d) if d.kind == Some(ConstraintKind::Style) => CardKind::Style,
                        _ => CardKind::Constraint,
                    };
                    app.set_card(card, CardState::Saved, Some((kind, id)));
                }
                app.done(message);
                self.leave(app)
            }
            Err(failure) => {
                self.refused(app, memory, &draft, failure);
                Flow::Stay
            }
        }
    }

    fn refused(&mut self, app: &mut App, memory: &Notebook, draft: &Draft, failure: Failure) {
        let name = |id: i64| {
            memory
                .subject(id)
                .ok()
                .and_then(|l| l.found)
                .map_or_else(|| format!("#{id}"), |s| s.display)
        };
        match (failure.kind, draft) {
            (FailureKind::Conflict(current), _) => {
                let (theirs, version) = current_draft(&current, name);
                self.step = Some(Step {
                    title: format!("Mục này vừa được sửa ở nơi khác (đang là bản {version})."),
                    lines: Vec::new(),
                    changes: field_changes(&theirs, draft),
                    sides: (format!("bản {version}"), "của bạn".into()),
                    choices: vec![
                        (
                            format!("Lưu bản của tôi thành bản {}", version + 1),
                            Act::Mine(theirs.clone(), version),
                        ),
                        (
                            format!("Bỏ bản của tôi, xem bản {version}"),
                            Act::Theirs(theirs, version),
                        ),
                        ("Sửa tiếp".into(), Act::Back),
                    ],
                    enter: 0,
                    alarm: true,
                });
            }
            (
                FailureKind::Deleted,
                Draft::Decision(DecisionDraft {
                    basis: Some(version), ..
                }),
            ) => {
                self.step = Some(Self::basis_gone(&self.display(), *version));
            }
            (FailureKind::Deleted, draft) if !matches!(draft, Draft::Decision(_)) => {
                let what = match draft {
                    Draft::Lesson(_) => "bài học",
                    Draft::Thesis(_) => "luận điểm",
                    Draft::Constraint(d) if d.kind == Some(ConstraintKind::Style) => "cách trình bày",
                    _ => "ràng buộc",
                };
                self.step = Some(Step {
                    title: "Mục này đã bị xoá ở nơi khác.".into(),
                    lines: Vec::new(),
                    changes: Vec::new(),
                    sides: Default::default(),
                    choices: vec![
                        (format!("Lưu thành {what} mới"), Act::New),
                        ("Huỷ".into(), Act::Back),
                    ],
                    enter: 0,
                    alarm: true,
                });
            }
            _ => {
                app.warn(failure.message.clone());
                self.error = Some(failure.message);
            }
        }
    }

    fn act(&mut self, app: &mut App, memory: &Arc<Notebook>, act: Act) -> Flow {
        match act {
            Act::Back => {}
            Act::Go(stage) => return self.go(app, memory, stage),
            Act::Mine(theirs, version) => {
                self.base = Some((theirs, version));
                return self.go(app, memory, Stage::Changes);
            }
            Act::Theirs(theirs, version) => {
                self.load(theirs, version);
                self.opened = self.state();
            }
            Act::New => {
                self.base = None;
                match &mut self.kind {
                    Kind::Constraint { id, .. } | Kind::Lesson { id, .. } => *id = None,
                    _ => {}
                }
                return self.save(app, memory);
            }
            Act::AsConstraint(text) => {
                let back = self.back;
                if Self::open(app, FormRequest::FromLesson(text), back) {
                    return Flow::Close;
                }
            }
            Act::Attach(version) => {
                if version.is_none() {
                    self.pick("basis", Some(1));
                    if let Kind::Decision { look, .. } = &mut self.kind {
                        look.thesis = None;
                    }
                }
                return self.save(app, memory);
            }
            Act::Look(thesis) => {
                if let Some(at) = self.fields.iter().position(|f| f.id == "basis") {
                    self.fields[at] = basis_field(thesis.version);
                }
                if let Kind::Decision { look, .. } = &mut self.kind {
                    look.thesis = Some(*thesis);
                }
            }
        }
        Flow::Stay
    }

    fn leave(&self, app: &mut App) -> Flow {
        if self.back {
            let tab = if self.card.is_some() && !app.pending_cards().is_empty() {
                0
            } else {
                1
            };
            MemoryPane::open(app, Some(tab));
        }
        Flow::Close
    }

    // ---- moving about

    fn buttons(&self) -> Vec<(&'static str, bool)> {
        let mut out = Vec::new();
        if matches!(self.kind, Kind::Thesis { .. }) {
            let count = self
                .fields
                .iter()
                .filter(|f| f.id.starts_with("conditions."))
                .count();
            out.push(("Thêm điều kiện", count < MAX_CONDITIONS));
        }
        out.push((
            if matches!(self.kind, Kind::Export) {
                "Xuất"
            } else {
                "Xác nhận"
            },
            self.can_save(),
        ));
        out
    }

    fn stops(&self) -> usize {
        self.fields.len() + self.buttons().len()
    }

    fn step_to(&mut self, back: bool) {
        let count = self.stops();
        loop {
            self.at = (self.at + if back { count - 1 } else { 1 }) % count;
            if self.fields.get(self.at).is_none_or(|f| !f.locked) {
                return;
            }
        }
    }

    fn press(&mut self, app: &mut App, memory: &Arc<Notebook>) -> Flow {
        let buttons = self.buttons();
        let at = self.at - self.fields.len();
        if !buttons[at].1 {
            return Flow::Stay;
        }
        self.error = None;
        if at + 1 < buttons.len() {
            let after = self
                .fields
                .iter()
                .rposition(|f| f.id.starts_with("conditions."))
                .map_or(0, |i| i + 1);
            let count = self
                .fields
                .iter()
                .filter(|f| f.id.starts_with("conditions."))
                .count();
            self.fields.insert(after, condition(count, ""));
            self.at = after;
            return Flow::Stay;
        }
        match self.kind {
            Kind::Export => {
                match memory.export(
                    self.picked("decisions") == Some(1),
                    self.picked("folder") == Some(1),
                ) {
                    Ok(file) => {
                        app.say_for(
                            Level::Success,
                            format!("Đã xuất sổ ghi nhớ: {}", file.display()),
                            12_000,
                        );
                        return self.leave(app);
                    }
                    Err(why) => {
                        app.fail(why.clone());
                        self.error = Some(why);
                    }
                }
                Flow::Stay
            }
            Kind::Code { .. } => self.enter_code(app),
            _ => self.go(app, memory, Stage::Warnings),
        }
    }

    fn enter_code(&self, app: &mut App) -> Flow {
        let (Kind::Code { decision }, code) = (&self.kind, self.get("code").trim().to_owned()) else {
            return Flow::Stay;
        };
        if code.is_empty() {
            return Flow::Stay;
        }
        let request = if *decision {
            FormRequest::Decision(code)
        } else {
            FormRequest::Thesis(code)
        };
        if Self::open(app, request, self.back) {
            Flow::Close
        } else {
            Flow::Stay
        }
    }

    // ---- drawing

    fn title(&self) -> String {
        match &self.kind {
            Kind::Constraint { id: Some(id), .. } => format!(
                "Sửa {} #{id}",
                if self.picked("kind") == Some(1) {
                    "cách trình bày"
                } else {
                    "ràng buộc"
                }
            ),
            Kind::Constraint { .. } => "Ghi nhớ".into(),
            Kind::Thesis { look, .. } if look.found.is_some() => format!("Luận điểm {}", self.display()),
            Kind::Thesis { .. } => format!("Luận điểm mới {}", self.display()),
            Kind::Lesson { id: Some(id), .. } => format!("Sửa bài học #{id}"),
            Kind::Lesson { .. } => "Bài học mới".into(),
            Kind::Decision { .. } => format!("Quyết định {}", self.display()),
            Kind::Code { decision: true } => "Quyết định mới".into(),
            Kind::Code { .. } => "Luận điểm mới".into(),
            Kind::Export => "Xuất sổ ghi nhớ ra Markdown".into(),
        }
    }

    /// What stands above the fields.
    fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some((_, version)) = &self.base {
            out.push(format!("Đang sửa từ bản {version}"));
        }
        match &self.kind {
            Kind::Thesis { alias, look, .. } => {
                if self.base.is_none() {
                    out.push(
                        match (&look.found, look.deleted_up_to) {
                            (Some(_), Some(_)) => "Luận điểm mới (bản trước đã xoá)",
                            (Some(_), None) => "Luận điểm mới",
                            _ => "Chủ đề mới",
                        }
                        .into(),
                    );
                }
                if let (None, Some((id, now, day))) = (&look.found, &look.retired) {
                    out.push(format!(
                        "«{}» từng là bí danh của chủ đề #{id} (nay là {now}), đã thôi dùng ngày {}. Lưu sẽ tạo chủ đề mới {}; muốn viết luận điểm cho chủ đề #{id} thì gõ /luandiem {now}.",
                        alias_key(alias),
                        format_date(day),
                        self.display()
                    ));
                }
                let state = look
                    .found
                    .as_ref()
                    .map(|s| s.thesis_state)
                    .filter(|s| matches!(s, ThesisState::Refuted | ThesisState::Closed));
                if let Some(state) = state.filter(|_| look.thesis.is_some()) {
                    out.push(format!(
                        "Trạng thái hiện tại: {}. Lưu bản mới đưa trạng thái về «đang theo dõi».",
                        state_label(state.as_str())
                    ));
                }
            }
            Kind::Decision { look, .. } => {
                out.push(LOCAL.into());
                let name = self.display();
                match (&look.thesis, &look.found) {
                    (Some(t), _) => {
                        out.push(format!("Căn cứ: luận điểm {name} bản {}", t.version));
                        out.push(format!("  {}", t.text));
                        out.extend(
                            t.conditions
                                .iter()
                                .enumerate()
                                .map(|(i, c)| format!("  ({}) {c}", i + 1)),
                        );
                    }
                    (None, Some(_)) => out.push(format!("{name} chưa có luận điểm")),
                    _ => out.push(format!(
                        "{name} chưa có trong sổ; lưu sẽ tạo chủ đề {name} (loại mã)."
                    )),
                }
            }
            _ => {}
        }
        out
    }

    /// And below them.
    fn info(&self, counts: &[FieldCount]) -> Vec<String> {
        let mut out = Vec::new();
        match &self.kind {
            Kind::Constraint { from_lesson, .. } => {
                let force: Vec<&Entry> = self.entries.iter().filter(|e| e.group == Group::Constraint).collect();
                if force.is_empty() {
                    out.push("Chưa có ràng buộc nào.".into());
                } else {
                    let names = force.iter().map(|e| format!("#{} {}", e.id, e.text.as_ref().unwrap_or(&e.title)));
                    out.push(format!("Ràng buộc đang có ({}): {}", force.len(), names.collect::<Vec<_>>().join(" · ")));
                }
                match counts.iter().find(|c| c.field == "total") {
                    Some(c) => out.push(format!("{} sau khi lưu: {}/{} ký tự", c.label, count(c.count), count(c.max))),
                    None => out.push("Chọn ngăn trước khi xác nhận.".into()),
                }
                if *from_lesson {
                    out.push("Mở từ form bài học: chỉ giữ câu này; các ô khác của bài học không được lưu.".into());
                }
                if let Some((_, Some(quote))) = &self.card {
                    out.push(format!("Mở từ thẻ gợi ý của model. Câu bạn đã gõ: \"{quote}\""));
                }
                out.push(GUIDE.into());
            }
            Kind::Code { .. } => out.push("Gõ mã hoặc tên chủ đề rồi Enter.".into()),
            Kind::Export => out.extend(
                [
                    "File ghi vào thư mục xuất của OpenTrading (exports trong thư mục dữ liệu), không phải thư mục làm việc.",
                    "Thư mục theo loại: mỗi mục một file Markdown có frontmatter, thêm README.md làm mục lục.",
                    "File xuất là bản sao; xoá trong sổ không xoá file này.",
                ]
                .map(str::to_owned),
            ),
            _ => out.push(GUIDE.into()),
        }
        out
    }

    fn draw_field(&self, panel: &mut Panel, i: usize, counts: &[FieldCount], cells: usize) {
        let (field, on) = (&self.fields[i], i == self.at);
        let mut head = vec![
            Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG)),
            Span::styled(
                field.label.clone(),
                if on { bold(theme::TANG) } else { fg(theme::TX2) },
            ),
        ];
        if let Some(c) = counts.iter().find(|c| c.field == field.id) {
            head.push(Span::styled(
                format!("  {}/{}", count(c.count), count(c.max)),
                fg(if c.over { theme::GIAM } else { theme::TX3 }),
            ));
        }
        let hint = match &field.input {
            _ if field.locked => "(không đổi được khi sửa)",
            Input::Choice(..) if on => "←/→ hoặc số để chọn",
            _ => &field.hint,
        };
        head.push(Span::styled(
            format!(
                "  {}",
                crate::ui::text::truncate(hint, cells.saturating_sub(width(&field.label) + 16))
            ),
            fg(theme::TX3),
        ));
        panel.line(head);
        match &field.input {
            Input::Text(editor) => {
                let rows = if editor.single { 3 } else { 6 };
                let drawn = editor.draw(cells.saturating_sub(4), rows, fg(theme::TX), &[]);
                let at = panel.body.len();
                if on {
                    panel.cursor = Some((4 + usize::from(drawn.cursor.0), at + usize::from(drawn.cursor.1)));
                    panel.focus = Some(at + drawn.lines.len());
                }
                let placeholder = if field.id.starts_with("conditions.") && editor.is_empty() {
                    "Sai nếu …"
                } else {
                    ""
                };
                for line in drawn.lines {
                    let mut spans = vec![Span::styled(
                        "  │ ",
                        fg(if on { theme::TANG } else { theme::RULE }),
                    )];
                    spans.push(Span::styled(placeholder, fg(theme::TX3)));
                    spans.extend(line.spans);
                    let used: usize = spans.iter().map(Span::width).sum();
                    spans.push(Span::raw(" ".repeat(cells.saturating_sub(used))));
                    for span in spans.iter_mut().skip(1).filter(|s| s.style.bg.is_none()) {
                        span.style = span.style.bg(theme::PANEL2);
                    }
                    panel.line(spans);
                }
            }
            Input::Choice(options, chosen) => {
                if on {
                    panel.focus = Some(panel.body.len() + options.len());
                }
                let mark = |i: usize| if *chosen == Some(i) { "◉" } else { "○" };
                if options.iter().any(|o| !o.1.is_empty()) {
                    for (i, (label, about)) in options.iter().enumerate() {
                        let color = if *chosen == Some(i) { theme::TX } else { theme::TX2 };
                        panel.text(
                            &format!("    {} {}. {label} — {about}", mark(i), i + 1),
                            cells,
                            fg(color),
                        );
                    }
                } else {
                    let all = options
                        .iter()
                        .enumerate()
                        .map(|(i, (label, _))| format!("{} {}. {label}", mark(i), i + 1));
                    panel.text(
                        &format!("    {}", all.collect::<Vec<_>>().join("   ")),
                        cells,
                        fg(theme::TX),
                    );
                }
            }
        }
    }
}

fn condition(i: usize, text: &str) -> Field {
    Field::line(&format!("conditions.{i}"), &format!("Điều kiện {}", i + 1), text)
}

fn basis_field(version: i64) -> Field {
    let label = format!("Gắn bản {version}");
    Field::choice(
        "basis",
        "Gắn luận điểm",
        &[(&label, ""), ("Không gắn luận điểm", "")],
        Some(0),
    )
}

impl Pane for FormPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        let Some(memory) = app.rt.memory() else {
            app.warn("Sổ ghi nhớ đã tắt; chưa lưu.");
            return Flow::Close;
        };
        if self.leaving {
            // Enter keeps the draft: dropping it takes the 1.
            match key.name.as_str() {
                "1" => return self.leave(app),
                "2" | "enter" | "esc" => self.leaving = false,
                _ => {}
            }
            return Flow::Stay;
        }
        if let Some(step) = &self.step {
            let chosen = match key.name.as_str() {
                "esc" => step.choices.last(),
                "enter" => step.choices.get(step.enter),
                _ => key.digit().and_then(|d| step.choices.get(d - 1)),
            };
            let Some(act) = chosen.map(|c| c.1.clone()) else {
                return Flow::Stay;
            };
            self.step = None;
            return self.act(app, &memory, act);
        }
        match key.name.as_str() {
            "tab" => self.step_to(false),
            "shift+tab" => self.step_to(true),
            "esc" if self.is_changed() => self.leaving = true,
            "esc" => return self.leave(app),
            _ if self.at >= self.fields.len() => match key.name.as_str() {
                "enter" => return self.press(app, &memory),
                "left" | "up" => self.step_to(true),
                "right" | "down" => self.step_to(false),
                _ => {}
            },
            _ => {
                let code = matches!(self.kind, Kind::Code { .. });
                let field = &mut self.fields[self.at];
                match &mut field.input {
                    Input::Text(editor) => {
                        self.error = None;
                        if key.is("enter") {
                            if code {
                                return self.enter_code(app);
                            }
                            if editor.single {
                                self.step_to(false);
                            } else {
                                editor.insert("\n");
                            }
                        } else if !editor.key(key) {
                            match key.name.as_str() {
                                "down" => self.step_to(false),
                                "up" => self.step_to(true),
                                _ => {}
                            }
                        }
                    }
                    Input::Choice(options, chosen) => {
                        let count = options.len();
                        match key.name.as_str() {
                            "right" | " " => *chosen = Some(chosen.map_or(0, |c| (c + 1) % count)),
                            "left" => *chosen = Some(chosen.map_or(count - 1, |c| (c + count - 1) % count)),
                            "enter" | "down" => self.step_to(false),
                            "up" => self.step_to(true),
                            _ => {
                                if let Some(d) = key.digit().filter(|d| *d <= count) {
                                    *chosen = Some(d - 1);
                                }
                            }
                        }
                        self.sector_for_tickers();
                    }
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if self.step.is_none()
            && !self.leaving
            && let Some(Field {
                input: Input::Text(editor),
                ..
            }) = self.fields.get_mut(self.at)
        {
            editor.insert(&normalize(text));
        }
    }

    fn keeps(&mut self) -> bool {
        if self.is_changed() && !self.leaving {
            (self.leaving, self.step) = (true, None);
            return true;
        }
        false
    }

    fn draw(&self, _app: &App, (cells, _): (usize, usize)) -> Panel {
        let mut panel = Panel::new(
            self.title(),
            "tab/shift+tab chuyển ô · số chọn ngăn · enter trên nút để bấm · esc đóng",
        );
        if self.leaving {
            panel.hint = "số để chọn · esc: sửa tiếp".into();
            panel.accent = Some(theme::THAM);
            panel.line(Line::styled("Bỏ nội dung đang sửa?", bold(theme::THAM)));
            panel.line(Line::styled("[1] Bỏ   [2] Sửa tiếp", fg(theme::TX)));
            return panel;
        }
        if let Some(step) = &self.step {
            panel.hint = "số để chọn · esc: lựa chọn cuối".into();
            if step.alarm {
                panel.accent = Some(theme::THAM);
            }
            panel.text(
                &step.title,
                cells,
                bold(if step.alarm { theme::THAM } else { theme::TX }),
            );
            step.lines
                .iter()
                .for_each(|l| panel.text(l, cells, fg(theme::THAM)));
            for change in &step.changes {
                panel.blank();
                panel.line(Line::styled(change.label.clone(), bold(theme::TX2)));
                for (side, value, color) in [
                    (&step.sides.0, &change.before, theme::GIAM),
                    (&step.sides.1, &change.after, theme::TANG),
                ] {
                    let value = if value.is_empty() { "(trống)" } else { value };
                    panel.text(&format!("  {side}: {value}"), cells, fg(color));
                }
            }
            let choices = step
                .choices
                .iter()
                .enumerate()
                .map(|(i, c)| format!("[{}] {}", i + 1, c.0));
            panel.foot = paragraph(&choices.collect::<Vec<_>>().join("   "), cells, fg(theme::TX));
            return panel;
        }
        let counts = self.counts();
        for note in self.notes() {
            panel.text(&note, cells, fg(theme::THAM));
        }
        for i in 0..self.fields.len() {
            self.draw_field(&mut panel, i, &counts, cells);
        }
        panel.blank();
        for line in self.info(&counts) {
            panel.text(&line, cells, fg(theme::TX3));
        }
        for problem in self.problems() {
            panel.text(&problem, cells, fg(theme::GIAM));
        }
        if let Some(draft) = self.draft(false) {
            for warning in draft_warnings(&draft, &self.entries, self.edited()) {
                panel.text(&format!("△ {}", warning.message), cells, fg(theme::THAM));
            }
        }
        if matches!(self.kind, Kind::Export) && self.picked("decisions") == Some(1) {
            panel.text(
                "File sẽ có nhật ký quyết định. Model đọc được file này nếu bạn đưa nó vào thư mục làm việc.",
                cells,
                fg(theme::THAM),
            );
        }
        if let Some(error) = &self.error {
            panel.text(error, cells, fg(theme::GIAM));
        }
        let mut line = Vec::new();
        for (i, (label, enabled)) in self.buttons().into_iter().enumerate() {
            let on = self.at == self.fields.len() + i;
            let style = match (enabled, on) {
                (false, _) => fg(theme::TX3),
                (true, true) => bold(theme::BG).bg(theme::TANG),
                (true, false) => fg(theme::TANG),
            };
            line.push(Span::styled(if on { "❯" } else { " " }, bold(theme::TANG)));
            line.push(Span::styled(format!(" {label} "), style));
            line.push(Span::raw("  "));
        }
        panel.foot = vec![Line::from(line)];
        panel
    }
}
