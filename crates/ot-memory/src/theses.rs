//! Thesis versions of a subject, numbered from its last version, which never goes down: a thesis deleted and
//! written again continues the count, so an old reference ("HPG bản 2") never points at new text.

use crate::error::{Current, ErrorKind, StoreError};
use crate::limits::Limit;
use crate::open::{Reader, Writer, first};
use crate::subjects::{find, require};
use crate::text::{optional_text, required_text, text_list};
use crate::types::{Entry, Saved, Source, Subject, ThesisInput, ThesisState, ThesisVersion};
use jiff::civil::Date;
use rusqlite::{Connection, params};

/// A list column. Anything else in it means the file was damaged.
pub(crate) fn parse_list(json: Option<&str>) -> Result<Vec<String>, StoreError> {
    let list = json.map_or_else(|| Ok(Vec::new()), serde_json::from_str);
    list.map_err(|_| StoreError::new(ErrorKind::Corrupt, "Dữ liệu danh sách trong kho memory bị hỏng."))
}

pub(crate) fn list_json(list: &[String]) -> String {
    serde_json::Value::from(list).to_string()
}

/// A real calendar day written YYYY-MM-DD; blank is none.
pub fn check_date(label: &str, value: Option<&str>) -> Result<Option<String>, StoreError> {
    let Some(day) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let real = day.len() == 10 && day.parse::<Date>().is_ok();
    let wrong = || {
        StoreError::new(
            ErrorKind::Invalid,
            format!("«{label}» phải là ngày dạng YYYY-MM-DD."),
        )
    };
    real.then(|| Some(day.to_owned())).ok_or_else(wrong)
}

pub(crate) fn version(
    db: &Connection,
    subject_id: i64,
    version: i64,
) -> Result<Option<Entry<ThesisVersion>>, StoreError> {
    let sql = "SELECT text, detail, conditions, review_by, valid_from, valid_to, source, deleted_at IS NOT NULL FROM thesis_versions WHERE subject_id = ? AND version = ?";
    let found = first(db, sql, [subject_id, version], |r| {
        if r.get(7)? {
            return Ok(None);
        }
        let conditions: Option<String> = r.get(2)?;
        let thesis = ThesisVersion {
            subject_id,
            version,
            text: r.get(0)?,
            detail: r.get(1)?,
            conditions: Vec::new(),
            review_by: r.get(3)?,
            valid_from: r.get(4)?,
            valid_to: r.get(5)?,
            source: r.get(6)?,
        };
        Ok(Some((thesis, conditions)))
    })?;
    Ok(match found {
        None => None,
        Some(None) => Some(Entry::Deleted),
        Some(Some((thesis, conditions))) => Some(Entry::Live(ThesisVersion {
            conditions: parse_list(conditions.as_deref())?,
            ..thesis
        })),
    })
}

/// The current version; none when the subject has no thesis, or it was deleted.
pub(crate) fn current(db: &Connection, subject: &Subject) -> Result<Option<ThesisVersion>, StoreError> {
    let Some(at) = subject.current_version else {
        return Ok(None);
    };
    Ok(match version(db, subject.id, at)? {
        Some(Entry::Live(thesis)) => Some(thesis),
        _ => None,
    })
}

/// The subject, checked against the thesis version the form read (none: "no thesis yet").
fn expect(db: &Connection, id: i64, expected: Option<i64>) -> Result<Subject, StoreError> {
    let subject = require(db, id)?;
    if subject.current_version != expected {
        let now = subject
            .current_version
            .map_or("chưa có luận điểm".into(), |v| format!("đang ở bản {v}"));
        let read = expected.map_or("chưa có luận điểm".into(), |v| format!("bản {v}"));
        let message = format!("Luận điểm của chủ đề #{id} vừa được sửa ở nơi khác ({now}, form đọc {read}).");
        let current = current(db, &subject)?.map(|t| Box::new(Current::Thesis(t)));
        return Err(StoreError {
            current,
            ..StoreError::new(ErrorKind::Conflict, message)
        });
    }
    Ok(subject)
}

/// The moment a version stops being current: the next one's start, or the deletion.
fn close(db: &Connection, subject: &Subject, at: &str) -> Result<(), StoreError> {
    let sql = "UPDATE thesis_versions SET valid_to = ? WHERE subject_id = ? AND version = ?";
    db.execute(sql, params![at, subject.id, subject.current_version])?;
    Ok(())
}

impl Reader<'_> {
    pub fn thesis(&self, subject: i64) -> Result<Option<ThesisVersion>, StoreError> {
        let db = self.db;
        find(db, subject)?.map_or(Ok(None), |s| current(db, &s))
    }

    pub fn thesis_version(&self, subject: i64, at: i64) -> Result<Option<Entry<ThesisVersion>>, StoreError> {
        let db = self.db;
        version(db, subject, at)
    }
}

impl Writer<'_> {
    pub fn save_thesis(
        &self,
        subject: i64,
        expected: Option<i64>,
        input: &ThesisInput,
    ) -> Result<Saved, StoreError> {
        let text = required_text("văn bản luận điểm", &input.text, Limit::ThesisText)?;
        let detail = optional_text("chi tiết luận điểm", input.detail.as_deref(), Limit::ThesisDetail)?;
        let conditions = text_list(
            "điều kiện",
            &input.conditions,
            Limit::ThesisConditions,
            Limit::ThesisCondition,
        )?;
        let review_by = check_date("hạn xem lại", input.review_by.as_deref())?;
        let at = self.at;
        let db = self.db;
        let s = expect(db, subject, expected)?;
        let version = s.last_version + 1;
        close(db, &s, at)?;
        let sql = "INSERT INTO thesis_versions (subject_id, version, text, detail, conditions, review_by, valid_from, source) VALUES (?, ?, ?, ?, ?, ?, ?, ?)";
        db.execute(
            sql,
            params![
                subject,
                version,
                text,
                detail,
                list_json(&conditions),
                review_by,
                at,
                Source::Manual
            ],
        )?;
        // A new version puts a refuted or closed thesis back under watch; its date moves only on a change.
        let sql = "UPDATE subjects SET last_version = ?1, current_version = ?1,
                thesis_state_at = CASE WHEN thesis_state = 'watching' THEN thesis_state_at ELSE ?2 END,
                thesis_state = 'watching' WHERE id = ?3";
        db.execute(sql, params![version, at, subject])?;
        Ok(Saved { id: subject, version })
    }

    pub fn set_thesis_state(
        &self,
        subject: i64,
        expected: i64,
        state: ThesisState,
    ) -> Result<(), StoreError> {
        if state == ThesisState::None {
            return Err(StoreError::new(
                ErrorKind::Invalid,
                "«trạng thái luận điểm» không hợp lệ; chỉ nhận: watching, refuted, closed.",
            ));
        }
        let at = self.at;
        let db = self.db;
        // Setting the same state again is not a change.
        if expect(db, subject, Some(expected))?.thesis_state != state {
            db.execute(
                "UPDATE subjects SET thesis_state = ?, thesis_state_at = ? WHERE id = ?",
                params![state, at, subject],
            )?;
        }
        Ok(())
    }

    /// The subject's whole thesis history goes; the count stays for the next one.
    pub fn delete_thesis(&self, subject: i64, expected: i64) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        let s = expect(db, subject, Some(expected))?;
        close(db, &s, at)?;
        let sql = "UPDATE thesis_versions SET text = NULL, detail = NULL, conditions = NULL, review_by = NULL, deleted_at = ? WHERE subject_id = ? AND deleted_at IS NULL";
        db.execute(sql, params![at, subject])?;
        db.execute("UPDATE subjects SET current_version = NULL, thesis_state = 'none', thesis_state_at = ? WHERE id = ?", params![at, subject])?;
        self.deleted.set(true);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};
    use crate::types::{SubjectInput, SubjectKind};
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/memory/store/theses";
        check_plain(module, "checkDate", |a| {
            match check_date(a[0].as_str().unwrap(), a.get(1).and_then(|v| v.as_str())) {
                Ok(day) => day.into(),
                Err(e) => json!({ "throws": e.message }),
            }
        });
        check_plain(module, "parseList", |a| match parse_list(a[0].as_str()) {
            Ok(list) => list.into(),
            Err(e) => json!({ "throws": e.message }),
        });
    }

    #[test]
    fn a_thesis_through_its_life() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("memory.db"), Options::default()).unwrap();
        let id = store
            .write(|w| {
                w.create_subject(&SubjectInput {
                    kind: SubjectKind::Ticker,
                    alias: "HPG".into(),
                    sector_id: None,
                    uppercase_only: false,
                })
            })
            .unwrap();
        let input = |text: &str| ThesisInput {
            text: text.into(),
            conditions: vec!["Biên gộp \"dưới\" 10%".into()],
            ..ThesisInput::default()
        };
        store.write(|w| w.save_thesis(id, None, &input("một"))).unwrap();
        assert_eq!(
            store
                .write(|w| w.save_thesis(id, None, &input("x")))
                .unwrap_err()
                .kind,
            ErrorKind::Conflict
        );
        store
            .write(|w| w.set_thesis_state(id, 1, ThesisState::Refuted))
            .unwrap();
        store
            .write(|w| w.save_thesis(id, Some(1), &input("hai")))
            .unwrap();
        let s = store.read(|r| r.subject(id)).unwrap().unwrap();
        assert_eq!(
            (s.thesis_state, s.current_version),
            (ThesisState::Watching, Some(2))
        );
        let Some(Entry::Live(old)) = store.read(|r| r.thesis_version(id, 1)).unwrap() else {
            panic!()
        };
        assert_eq!(
            old.valid_to,
            store.read(|r| r.thesis(id)).unwrap().map(|t| t.valid_from)
        );
        assert_eq!(
            store
                .write(|w| w.set_thesis_state(id, 2, ThesisState::None))
                .unwrap_err()
                .kind,
            ErrorKind::Invalid
        );
        store.write(|w| w.delete_thesis(id, 2)).unwrap();
        assert_eq!(
            (
                store.read(|r| r.thesis(id)).unwrap(),
                store.read(|r| r.thesis_version(id, 1)).unwrap()
            ),
            (None, Some(Entry::Deleted))
        );
        let gone = store
            .write(|w| w.save_thesis(id, Some(2), &input("x")))
            .unwrap_err();
        assert!(gone.message.contains("(chưa có luận điểm, form đọc bản 2)") && gone.current.is_none());
        assert_eq!(
            store
                .write(|w| w.save_thesis(id, None, &input("ba")))
                .unwrap()
                .version,
            3
        );
    }
}
