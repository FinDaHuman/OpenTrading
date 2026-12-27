//! memory.db opened for one read at a time, whatever /config chose for memory: the constraints every turn is
//! bound by, and whether a memory block in a session's history may stay.
//!
//! A mask written to a session file can never be taken back, so "deleted" is said only when the store proves
//! it. A store without the item (made again on another machine, restored from an older backup) proves nothing,
//! nor does one where the content differs: both are a mismatch, masked in what is sent and never in the file.

use super::binding::{ConstraintLine, ConstraintReader, SourceFailure};
use super::escape::escape_line;
use super::history::{HistoryBlock, ItemRef};
use super::redaction::{BlockVerdict, RedactionCheck, StoreCheck};
use super::render::{self, Lesson, Thesis, ThesisOptions};
use crate::prompt::assemble::Role;
use crate::timed::{Limits, disk_reason, is_passing, timed_read, timeout_reason};
use async_trait::async_trait;
use ot_base::paths::Home;
use ot_memory::{ErrorKind, PresenceRef, Present, ReadOnly, StoreError, is_lasting};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

const BUSY_TIMEOUT: Duration = Duration::from_millis(100);

enum Failed {
    Disk(io::Error),
    Store(StoreError),
}

/// Why the store cannot be read, in a few words for the model; the user gets the whole message.
pub fn store_reason(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NewerSchema => "kho do phiên bản OpenTrading mới hơn tạo",
        ErrorKind::NotAStore => "file không phải kho memory của OpenTrading",
        ErrorKind::Corrupt => "dữ liệu trong kho bị hỏng",
        ErrorKind::Busy => "một cửa sổ OpenTrading khác đang nâng cấp kho",
        ErrorKind::OpenFailed => "không mở được file kho",
        _ => "kho báo lỗi khi đọc",
    }
}

/// The user's `memory.db`, read and closed at once.
pub struct StoredMemory {
    file: PathBuf,
    limits: Limits,
}

impl StoredMemory {
    pub fn new(home: &Home) -> Self {
        Self {
            file: home.dir().join("memory.db"),
            limits: Limits::default(),
        }
    }

    async fn read<T: Send + 'static>(
        &self,
        work: impl Fn(ReadOnly) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, SourceFailure> {
        let file = self.file.clone();
        let once = move || {
            // Looked at first: a store that is there but cannot be reached is never taken for no store.
            match std::fs::metadata(&file) {
                Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
                    return work(ReadOnly::Missing).map_err(Failed::Store);
                }
                looked => looked.map_err(Failed::Disk)?,
            };
            ReadOnly::open(&file, BUSY_TIMEOUT)
                .and_then(&work)
                .map_err(Failed::Store)
        };
        let passing = |e: &Failed| match e {
            Failed::Disk(e) => is_passing(e),
            Failed::Store(e) => e.kind == ErrorKind::Busy,
        };
        let failure = |reason: String| SourceFailure {
            file: self.file.clone(),
            reason,
            ..SourceFailure::default()
        };
        match timed_read(once, passing, self.limits).await {
            None => Err(failure(timeout_reason(self.limits.deadline))),
            Some(Err(Failed::Disk(e))) => Err(failure(disk_reason(&e, &self.file))),
            Some(Err(Failed::Store(e))) => Err(SourceFailure {
                lasting: is_lasting(e.kind),
                newer_schema: e.kind == ErrorKind::NewerSchema,
                ..failure(store_reason(e.kind).into())
            }),
            Some(Ok(value)) => Ok(value),
        }
    }
}

#[async_trait]
impl ConstraintReader for StoredMemory {
    /// The same for every role: a subagent keeps the user's constraints too.
    async fn read(&self, _role: Role) -> Result<Vec<ConstraintLine>, SourceFailure> {
        self.read(|store| {
            let ReadOnly::Open(mut store) = store else {
                return Ok(Vec::new());
            };
            let lines = store.constraints()?.into_iter();
            Ok(lines
                .map(|c| ConstraintLine {
                    id: c.id,
                    version: c.version,
                    text: c.text,
                })
                .collect())
        })
        .await
    }
}

const DETAIL: &str = "Chi tiết: ";

/// The lines a version cannot change without becoming a new one. "Trạng thái:", "Liên quan:" and "Áp dụng cho:"
/// follow the subject and are left out. A field goes on over lines indented by two spaces.
fn fixed_lines<'a>(item: &ItemRef, lines: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let fixed: &[&str] = match item {
        ItemRef::Thesis(_) => &["Luận điểm: ", "Sai nếu: ", "Hạn xem lại: ", DETAIL],
        ItemRef::Lesson(_) => &["Tiêu đề: ", "Tóm tắt: ", "Ngoại lệ: ", DETAIL, "Tag: "],
    };
    let mut keep = false;
    lines
        .filter(|line| {
            if !line.starts_with("  ") {
                keep = fixed.iter().any(|f| line.starts_with(f));
            }
            keep
        })
        .collect()
}

/// The block as the code that wrote it writes the stored version.
fn rebuilt(stored: &Present, with_detail: bool) -> Option<String> {
    Some(match stored {
        Present::Deleted => return None,
        Present::Lesson {
            title,
            summary,
            exceptions,
            detail,
            tags,
        } => render::lesson_block(&Lesson {
            title: title.clone(),
            summary: summary.clone(),
            exceptions: exceptions.clone(),
            detail: detail.clone(),
            tags: tags.clone(),
            ..Lesson::default()
        }),
        Present::Thesis(t) => {
            let thesis = Thesis {
                text: t.text.clone(),
                conditions: t.conditions.clone(),
                review_by: t.review_by.clone(),
                detail: t.detail.clone(),
                ..Thesis::default()
            };
            // memory_read adds the detail, the reminder never does: compared only when the block has it.
            render::thesis_block(
                &thesis,
                &ThesisOptions {
                    detail: with_detail,
                    ..ThesisOptions::default()
                },
            )
        }
    })
}

fn verdict(block: &HistoryBlock, stored: &[Present]) -> BlockVerdict {
    if stored.iter().all(|p| *p == Present::Deleted) {
        // A label right after the output cap's mark may be stored text: never proof of a delete.
        return if block.label_sure && !stored.is_empty() {
            BlockVerdict::Deleted
        } else {
            BlockVerdict::Mismatch
        };
    }
    if !block.complete {
        return BlockVerdict::Live;
    }
    let mine = fixed_lines(&block.item, block.lines.iter().map(String::as_str));
    let with_detail = block.lines.iter().any(|l| l.starts_with(DETAIL));
    // A thesis name reused by another subject: one with this exact content is enough.
    let same = stored
        .iter()
        .filter_map(|p| rebuilt(p, with_detail))
        .any(|text| fixed_lines(&block.item, text.lines().skip(1)) == mine);
    if same {
        BlockVerdict::Live
    } else {
        BlockVerdict::Mismatch
    }
}

#[async_trait]
impl RedactionCheck for StoredMemory {
    async fn check(&self, blocks: &[HistoryBlock]) -> StoreCheck {
        if blocks.is_empty() {
            return StoreCheck::Checked(Vec::new());
        }
        let refs: Vec<PresenceRef> = blocks
            .iter()
            .map(|b| match &b.item {
                ItemRef::Lesson(id) => PresenceRef::Lesson {
                    id: *id,
                    version: b.version,
                },
                ItemRef::Thesis(name) => PresenceRef::Thesis {
                    name: name.clone(),
                    version: b.version,
                },
            })
            .collect();
        // Only the answers leave: nothing read from the store outlives this call.
        let blocks = blocks.to_vec();
        let read = self.read(move |store| {
            Ok(match store {
                ReadOnly::Missing => StoreCheck::Missing,
                // A file with no tables yet says nothing about what was deleted.
                ReadOnly::Empty => StoreCheck::Failed("kho memory chưa có dữ liệu".into()),
                ReadOnly::Open(mut store) => {
                    let found = store.presence(&refs, escape_line)?;
                    StoreCheck::Checked(blocks.iter().zip(&found).map(|(b, f)| verdict(b, f)).collect())
                }
            })
        });
        read.await
            .unwrap_or_else(|failure| StoreCheck::Failed(failure.reason))
    }
}

/// The user's constraints are sent whatever memory is chosen; this says how many, for the /memory screen.
pub async fn constraint_count(home: &Home) -> Option<usize> {
    let stored = StoredMemory::new(home);
    ConstraintReader::read(&stored, Role::Main)
        .await
        .ok()
        .map(|c| c.len())
}
