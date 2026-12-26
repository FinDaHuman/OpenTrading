//! Lessons: versioned like constraints, each version with the subjects (tickers or sectors) it applies to.

use crate::error::{Current, ErrorKind, StoreError};
use crate::limits::Limit;
use crate::open::{Reader, Writer, all, first};
use crate::subjects::require;
use crate::text::{check_count, optional_text, required_text, text_list};
use crate::theses::{list_json, parse_list};
use crate::types::{Entry, LessonInput, LessonVersion, Saved, Source, SubjectKind};
use rusqlite::{Connection, params};

/// (current version, deleted)
fn row(db: &Connection, id: i64) -> Result<Option<(i64, bool)>, StoreError> {
    first(
        db,
        "SELECT current_version, deleted_at IS NOT NULL FROM lessons WHERE id = ?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

fn version(db: &Connection, id: i64, version: i64) -> Result<Option<LessonVersion>, StoreError> {
    let sql = "SELECT title, summary, exceptions, detail, tags, source, created_at FROM lesson_versions WHERE lesson_id = ? AND version = ? AND title IS NOT NULL";
    let found = first(db, sql, [id, version], |r| {
        let tags: Option<String> = r.get(4)?;
        let lesson = LessonVersion {
            id,
            version,
            title: r.get(0)?,
            summary: r.get(1)?,
            applies_to: Vec::new(),
            exceptions: r.get(2)?,
            detail: r.get(3)?,
            tags: Vec::new(),
            source: r.get(5)?,
            created_at: r.get(6)?,
        };
        Ok((lesson, tags))
    })?;
    let Some((lesson, tags)) = found else {
        return Ok(None);
    };
    let sql = "SELECT subject_id FROM lesson_applies WHERE lesson_id = ? AND version = ? ORDER BY position";
    let applies_to = all(db, sql, [id, version], |r| r.get(0))?;
    Ok(Some(LessonVersion {
        applies_to,
        tags: parse_list(tags.as_deref())?,
        ..lesson
    }))
}

/// Active lessons at their current version, by number.
pub(crate) fn active(db: &Connection) -> Result<Vec<LessonVersion>, StoreError> {
    let sql = "SELECT id, current_version FROM lessons WHERE deleted_at IS NULL ORDER BY id";
    let ids: Vec<(i64, i64)> = all(db, sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(ids
        .into_iter()
        .map(|(id, v)| version(db, id, v))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect())
}

fn clean(input: &LessonInput) -> Result<LessonInput, StoreError> {
    // Repeats are dropped, the first kept, before the count is checked.
    let mut applies_to: Vec<i64> = Vec::new();
    for id in &input.applies_to {
        if !applies_to.contains(id) {
            applies_to.push(*id);
        }
    }
    check_count("áp dụng cho", applies_to.len(), Limit::LessonAppliesTo)?;
    Ok(LessonInput {
        title: required_text("tiêu đề bài học", &input.title, Limit::LessonTitle)?,
        summary: required_text("tóm tắt bài học", &input.summary, Limit::LessonSummary)?,
        exceptions: optional_text("ngoại lệ", input.exceptions.as_deref(), Limit::LessonExceptions)?,
        detail: optional_text("chi tiết bài học", input.detail.as_deref(), Limit::LessonDetail)?,
        tags: text_list("tag", &input.tags, Limit::LessonTags, Limit::LessonTag)?,
        applies_to,
    })
}

fn insert(
    db: &Connection,
    id: i64,
    version: i64,
    v: &LessonInput,
    source: Source,
    at: &str,
) -> Result<(), StoreError> {
    for subject in &v.applies_to {
        if require(db, *subject)?.kind == SubjectKind::Market {
            return Err(StoreError::new(
                ErrorKind::Invalid,
                "Bài học chỉ áp dụng cho chủ đề loại mã hoặc ngành.",
            ));
        }
    }
    let sql = "INSERT INTO lesson_versions (lesson_id, version, title, summary, exceptions, detail, tags, source, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)";
    db.execute(
        sql,
        params![
            id,
            version,
            v.title,
            v.summary,
            v.exceptions,
            v.detail,
            list_json(&v.tags),
            source,
            at
        ],
    )?;
    for (position, subject) in v.applies_to.iter().enumerate() {
        let sql = "INSERT INTO lesson_applies (lesson_id, version, position, subject_id) VALUES (?, ?, ?, ?)";
        db.execute(sql, params![id, version, position as i64, subject])?;
    }
    Ok(())
}

fn expect(db: &Connection, id: i64, expected: i64) -> Result<(), StoreError> {
    let (current, deleted) = row(db, id)?
        .ok_or_else(|| StoreError::new(ErrorKind::NotFound, format!("Không có bài học #{id}.")))?;
    if deleted {
        return Err(StoreError::new(
            ErrorKind::Deleted,
            format!("Bài học #{id} đã bị xoá."),
        ));
    }
    if current != expected {
        let message =
            format!("Bài học #{id} vừa được sửa ở nơi khác (đang ở bản {current}, form đọc bản {expected}).");
        let current = version(db, id, current)?.map(|l| Box::new(Current::Lesson(l)));
        return Err(StoreError {
            current,
            ..StoreError::new(ErrorKind::Conflict, message)
        });
    }
    Ok(())
}

impl Reader<'_> {
    pub fn lessons(&self) -> Result<Vec<LessonVersion>, StoreError> {
        active(self.db)
    }

    pub fn lesson(&self, id: i64) -> Result<Option<Entry<LessonVersion>>, StoreError> {
        let db = self.db;
        match row(db, id)? {
            None => Ok(None),
            Some((_, true)) => Ok(Some(Entry::Deleted)),
            Some((current, false)) => Ok(version(db, id, current)?.map(Entry::Live)),
        }
    }
}

impl Writer<'_> {
    pub fn add_lesson(&self, input: &LessonInput, source: Source) -> Result<Saved, StoreError> {
        let (v, at) = (clean(input)?, self.at);
        let db = self.db;
        db.execute("INSERT INTO lessons (current_version) VALUES (1)", [])?;
        let id = db.last_insert_rowid();
        insert(db, id, 1, &v, source, at)?;
        Ok(Saved { id, version: 1 })
    }

    pub fn revise_lesson(&self, id: i64, expected: i64, input: &LessonInput) -> Result<Saved, StoreError> {
        let (v, at) = (clean(input)?, self.at);
        let db = self.db;
        expect(db, id, expected)?;
        let version = expected + 1;
        insert(db, id, version, &v, Source::Manual, at)?;
        db.execute(
            "UPDATE lessons SET current_version = ? WHERE id = ?",
            [version, id],
        )?;
        Ok(Saved { id, version })
    }

    /// Every version's content and subjects go; the number and the version numbers stay.
    pub fn delete_lesson(&self, id: i64, expected: i64) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        expect(db, id, expected)?;
        db.execute("UPDATE lessons SET deleted_at = ? WHERE id = ?", params![at, id])?;
        db.execute("UPDATE lesson_versions SET title = NULL, summary = NULL, exceptions = NULL, detail = NULL, tags = NULL WHERE lesson_id = ?", [id])?;
        db.execute("DELETE FROM lesson_applies WHERE lesson_id = ?", [id])?;
        self.deleted.set(true);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};
    use crate::types::SubjectInput;

    #[test]
    fn versions_and_subjects() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("memory.db"), Options::default()).unwrap();
        let make = |kind, alias: &str| {
            store
                .write(|w| {
                    w.create_subject(&SubjectInput {
                        kind,
                        alias: alias.into(),
                        sector_id: None,
                        uppercase_only: false,
                    })
                })
                .unwrap()
        };
        let (bank, market) = (
            make(SubjectKind::Sector, "Ngân hàng"),
            make(SubjectKind::Market, "VNINDEX"),
        );
        let input = |title: &str, applies_to: Vec<i64>| LessonInput {
            title: title.into(),
            summary: "s".into(),
            applies_to,
            tags: vec!["định giá".into()],
            ..LessonInput::default()
        };
        assert_eq!(
            store
                .write(|w| w.add_lesson(&input("a", vec![bank, market]), Source::Manual))
                .unwrap_err()
                .kind,
            ErrorKind::Invalid
        );
        assert_eq!(
            store
                .write(|w| w.add_lesson(&input("a", vec![bank, bank]), Source::Card))
                .unwrap(),
            Saved { id: 1, version: 1 }
        );
        store
            .write(|w| w.revise_lesson(1, 1, &input("b", vec![])))
            .unwrap();
        let conflict = store
            .write(|w| w.revise_lesson(1, 1, &input("c", vec![])))
            .unwrap_err();
        assert!(
            matches!(conflict.current.as_deref(), Some(Current::Lesson(l)) if l.title == "b" && l.applies_to.is_empty())
        );
        store.write(|w| w.delete_lesson(1, 2)).unwrap();
        assert_eq!(
            (
                store.read(|r| r.lesson(1)).unwrap(),
                store.read(|r| r.lessons()).unwrap().len()
            ),
            (Some(Entry::Deleted), 0)
        );
        assert_eq!(
            store
                .write(|w| w.add_lesson(&input("d", vec![]), Source::Manual))
                .unwrap()
                .id,
            2
        );
    }
}
