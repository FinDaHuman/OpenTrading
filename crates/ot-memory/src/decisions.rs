//! The decision log: added to, never changed, and on this machine only. A decision records the thesis version
//! the user was looking at (given by the form, not looked up when writing) and the constraint-set counter.

use crate::constraints::constraint_set;
use crate::error::{ErrorKind, StoreError};
use crate::limits::Limit;
use crate::open::{Reader, Writer, all, first};
use crate::subjects::require;
use crate::text::{optional_text, required_text};
use crate::theses::{check_date, version};
use crate::types::{Basis, Decision, DecisionInput, Entry, Source};
use rusqlite::params;

impl Reader<'_> {
    /// The user's own log, without the deleted ones.
    pub fn decisions(&self) -> Result<Vec<Decision>, StoreError> {
        let db = self.db;
        let sql = "SELECT id, subject_id, thesis_version, constraint_set, action, reason, expectation, confidence, review_on, change_mind, source, created_at
                FROM decisions WHERE deleted_at IS NULL ORDER BY id";
        let mut list = all(db, sql, [], |r| {
            Ok(Decision {
                id: r.get(0)?,
                subject_id: r.get(1)?,
                basis: r.get::<_, Option<i64>>(2)?.map(|version| Basis {
                    version,
                    deleted: false,
                }),
                constraint_set: r.get(3)?,
                action: r.get(4)?,
                reason: r.get(5)?,
                expectation: r.get(6)?,
                confidence: r.get(7)?,
                review_on: r.get(8)?,
                change_mind: r.get(9)?,
                source: r.get(10)?,
                created_at: r.get(11)?,
            })
        })?;
        // Only a reference: when the thesis was deleted, it reads as deleted instead of keeping the text.
        for d in &mut list {
            if let Some(basis) = &mut d.basis {
                basis.deleted = !matches!(version(db, d.subject_id, basis.version)?, Some(Entry::Live(_)));
            }
        }
        Ok(list)
    }
}

impl Writer<'_> {
    pub fn add_decision(&self, input: &DecisionInput) -> Result<i64, StoreError> {
        let action = required_text("việc", &input.action, Limit::DecisionAction)?;
        let reason = required_text("lý do", &input.reason, Limit::DecisionReason)?;
        let expectation = optional_text(
            "kỳ vọng",
            input.expectation.as_deref(),
            Limit::DecisionExpectation,
        )?;
        let change_mind = optional_text(
            "điều gì làm đổi ý",
            input.change_mind.as_deref(),
            Limit::DecisionChangeMind,
        )?;
        let review_on = check_date("ngày xem lại", input.review_on.as_deref())?;
        let (subject, basis, at) = (input.subject_id, input.thesis_version, self.at);
        let db = self.db;
        require(db, subject)?;
        if let Some(basis) = basis {
            match version(db, subject, basis)? {
                Some(Entry::Live(_)) => {}
                Some(Entry::Deleted) => {
                    return Err(StoreError::new(
                        ErrorKind::Deleted,
                        format!("Luận điểm bản {basis} của chủ đề #{subject} đã bị xoá."),
                    ));
                }
                None => {
                    return Err(StoreError::new(
                        ErrorKind::NotFound,
                        format!("Chủ đề #{subject} không có luận điểm bản {basis}."),
                    ));
                }
            }
        }
        let sql = "INSERT INTO decisions (subject_id, thesis_version, constraint_set, action, reason, expectation, confidence, review_on, change_mind, source, created_at)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
        db.execute(
            sql,
            params![
                subject,
                basis,
                constraint_set(db)?,
                action,
                reason,
                expectation,
                input.confidence,
                review_on,
                change_mind,
                Source::Manual,
                at
            ],
        )?;
        Ok(db.last_insert_rowid())
    }

    /// The content goes, the number stays.
    pub fn delete_decision(&self, id: i64) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        match first(
            db,
            "SELECT deleted_at IS NOT NULL FROM decisions WHERE id = ?",
            [id],
            |r| r.get(0),
        )? {
            None => {
                return Err(StoreError::new(
                    ErrorKind::NotFound,
                    format!("Không có quyết định #{id}."),
                ));
            }
            Some(true) => {
                return Err(StoreError::new(
                    ErrorKind::Deleted,
                    format!("Quyết định #{id} đã bị xoá."),
                ));
            }
            Some(false) => {}
        }
        let sql = "UPDATE decisions SET action = NULL, reason = NULL, expectation = NULL, confidence = NULL, review_on = NULL, change_mind = NULL, deleted_at = ? WHERE id = ?";
        db.execute(sql, params![at, id])?;
        self.deleted.set(true);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};
    use crate::types::{SubjectInput, SubjectKind, ThesisInput};

    #[test]
    fn a_decision_keeps_what_it_rested_on() {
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
        store
            .write(|w| {
                w.save_thesis(
                    id,
                    None,
                    &ThesisInput {
                        text: "một".into(),
                        ..ThesisInput::default()
                    },
                )
            })
            .unwrap();
        let input = |basis| DecisionInput {
            subject_id: id,
            thesis_version: basis,
            action: "Mua".into(),
            reason: "Rẻ".into(),
            ..DecisionInput::default()
        };
        assert_eq!(
            (
                store.write(|w| w.add_decision(&input(Some(1)))).unwrap(),
                store.write(|w| w.add_decision(&input(None))).unwrap()
            ),
            (1, 2)
        );
        assert_eq!(
            store.write(|w| w.add_decision(&input(Some(9)))).unwrap_err().kind,
            ErrorKind::NotFound
        );
        store.write(|w| w.delete_thesis(id, 1)).unwrap();
        assert_eq!(
            store.write(|w| w.add_decision(&input(Some(1)))).unwrap_err().kind,
            ErrorKind::Deleted
        );
        let list = store.read(|r| r.decisions()).unwrap();
        assert_eq!(
            (list[0].basis, list[1].basis),
            (
                Some(Basis {
                    version: 1,
                    deleted: true
                }),
                None
            )
        );
        store.write(|w| w.delete_decision(1)).unwrap();
        assert_eq!(
            (
                store.read(|r| r.decisions()).unwrap().len(),
                store.write(|w| w.delete_decision(1)).unwrap_err().kind
            ),
            (1, ErrorKind::Deleted)
        );
    }
}
