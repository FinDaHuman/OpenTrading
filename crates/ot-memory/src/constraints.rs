//! Constraints and presentation style: versioned texts, plus the counter of the constraint set that decisions
//! record.

use crate::error::{Current, ErrorKind, StoreError};
use crate::limits::{Limit, count_chars};
use crate::open::{Reader, Writer, all, first};
use crate::text::{check_total, required_text};
use crate::types::{ConstraintKind, ConstraintVersion, Entry, Saved, Source};
use rusqlite::{Connection, params};

impl ConstraintKind {
    fn name(self) -> &'static str {
        if self == Self::Constraint {
            "ràng buộc"
        } else {
            "cách trình bày"
        }
    }

    fn limits(self) -> (Limit, Limit) {
        if self == Self::Constraint {
            (Limit::ConstraintItem, Limit::ConstraintTotal)
        } else {
            (Limit::StyleTotal, Limit::StyleTotal)
        }
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

struct Row {
    kind: ConstraintKind,
    current: i64,
    deleted: bool,
}

fn row(db: &Connection, id: i64) -> Result<Option<Row>, StoreError> {
    let sql = "SELECT kind, current_version, deleted_at IS NOT NULL FROM constraints WHERE id = ?";
    first(db, sql, [id], |r| {
        Ok(Row {
            kind: r.get(0)?,
            current: r.get(1)?,
            deleted: r.get(2)?,
        })
    })
}

fn version(
    db: &Connection,
    id: i64,
    kind: ConstraintKind,
    version: i64,
) -> Result<Option<ConstraintVersion>, StoreError> {
    let sql = "SELECT text, source, created_at FROM constraint_versions WHERE constraint_id = ? AND version = ? AND text IS NOT NULL";
    first(db, sql, [id, version], |r| {
        Ok(ConstraintVersion {
            id,
            kind,
            version,
            text: r.get(0)?,
            source: r.get(1)?,
            created_at: r.get(2)?,
        })
    })
}

pub(crate) fn constraint_set(db: &Connection) -> Result<i64, StoreError> {
    Ok(db.query_row(
        "SELECT value FROM counters WHERE name = 'constraint_set'",
        [],
        |r| r.get(0),
    )?)
}

/// Active entries of one kind at their current version, oldest first.
pub(crate) fn active(db: &Connection, kind: ConstraintKind) -> Result<Vec<ConstraintVersion>, StoreError> {
    let sql = "SELECT c.id, v.version, v.text, v.source, v.created_at FROM constraints c
        JOIN constraint_versions v ON v.constraint_id = c.id AND v.version = c.current_version
        WHERE c.kind = ? AND c.deleted_at IS NULL ORDER BY c.id";
    all(db, sql, [kind], |r| {
        Ok(ConstraintVersion {
            id: r.get(0)?,
            kind,
            version: r.get(1)?,
            text: r.get(2)?,
            source: r.get(3)?,
            created_at: r.get(4)?,
        })
    })
}

/// The text of a save, checked against its own limit and the kind's total, without the entry it replaces.
fn checked(
    db: &Connection,
    kind: ConstraintKind,
    text: &str,
    except: Option<i64>,
) -> Result<String, StoreError> {
    let (each, total) = kind.limits();
    let text = required_text(kind.name(), text, each)?;
    let others = active(db, kind)?
        .iter()
        .filter(|c| Some(c.id) != except)
        .map(|c| count_chars(&c.text))
        .sum();
    let what = if kind == ConstraintKind::Constraint {
        "các ràng buộc"
    } else {
        "cách trình bày"
    };
    check_total(what, others, count_chars(&text), total)?;
    Ok(text)
}

/// The entry to change, checked against the version the form read.
fn expect(db: &Connection, id: i64, expected: i64) -> Result<Row, StoreError> {
    let r = row(db, id)?
        .ok_or_else(|| StoreError::new(ErrorKind::NotFound, format!("Không có ràng buộc #{id}.")))?;
    let name = capital(r.kind.name());
    if r.deleted {
        return Err(StoreError::new(
            ErrorKind::Deleted,
            format!("{name} #{id} đã bị xoá."),
        ));
    }
    if r.current != expected {
        let message = format!(
            "{name} #{id} vừa được sửa ở nơi khác (đang ở bản {}, form đọc bản {expected}).",
            r.current
        );
        let current = version(db, id, r.kind, r.current)?.map(|v| Box::new(Current::Constraint(v)));
        return Err(StoreError {
            current,
            ..StoreError::new(ErrorKind::Conflict, message)
        });
    }
    Ok(r)
}

fn insert(
    db: &Connection,
    id: i64,
    version: i64,
    text: &str,
    source: Source,
    at: &str,
) -> Result<(), StoreError> {
    let sql = "INSERT INTO constraint_versions (constraint_id, version, text, source, created_at) VALUES (?, ?, ?, ?, ?)";
    db.execute(sql, params![id, version, text, source, at])?;
    Ok(())
}

fn count(db: &Connection, kind: ConstraintKind) -> Result<(), StoreError> {
    if kind == ConstraintKind::Constraint {
        db.execute(
            "UPDATE counters SET value = value + 1 WHERE name = 'constraint_set'",
            [],
        )?;
    }
    Ok(())
}

impl Reader<'_> {
    pub fn constraints(&self, kind: ConstraintKind) -> Result<Vec<ConstraintVersion>, StoreError> {
        let db = self.db;
        active(db, kind)
    }

    pub fn constraint(&self, id: i64) -> Result<Option<Entry<ConstraintVersion>>, StoreError> {
        let db = self.db;
        match row(db, id)? {
            None => Ok(None),
            Some(r) if r.deleted => Ok(Some(Entry::Deleted)),
            Some(r) => Ok(version(db, id, r.kind, r.current)?.map(Entry::Live)),
        }
    }
}

impl Writer<'_> {
    pub fn add_constraint(
        &self,
        kind: ConstraintKind,
        text: &str,
        source: Source,
    ) -> Result<Saved, StoreError> {
        let at = self.at;
        let db = self.db;
        let text = checked(db, kind, text, None)?;
        db.execute(
            "INSERT INTO constraints (kind, current_version) VALUES (?, 1)",
            [kind],
        )?;
        let id = db.last_insert_rowid();
        insert(db, id, 1, &text, source, at)?;
        count(db, kind)?;
        Ok(Saved { id, version: 1 })
    }

    pub fn revise_constraint(&self, id: i64, expected: i64, text: &str) -> Result<Saved, StoreError> {
        let at = self.at;
        let db = self.db;
        let r = expect(db, id, expected)?;
        let text = checked(db, r.kind, text, Some(id))?;
        let version = r.current + 1;
        insert(db, id, version, &text, Source::Manual, at)?;
        db.execute(
            "UPDATE constraints SET current_version = ? WHERE id = ?",
            [version, id],
        )?;
        count(db, r.kind)?;
        Ok(Saved { id, version })
    }

    /// Every version's text goes; the id and the version numbers stay.
    pub fn delete_constraint(&self, id: i64, expected: i64) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        let r = expect(db, id, expected)?;
        db.execute(
            "UPDATE constraints SET deleted_at = ? WHERE id = ?",
            params![at, id],
        )?;
        db.execute(
            "UPDATE constraint_versions SET text = NULL WHERE constraint_id = ?",
            [id],
        )?;
        count(db, r.kind)?;
        self.deleted.set(true);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};

    #[test]
    fn versions_limits_and_the_set_counter() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("memory.db"), Options::default()).unwrap();
        let add = |kind, text: &str| store.write(|w| w.add_constraint(kind, text, Source::Manual));
        let set = || store.read(|r| constraint_set(r.db)).unwrap();
        let one = add(ConstraintKind::Constraint, "  Không margin\n").unwrap();
        assert_eq!((one, set()), (Saved { id: 1, version: 1 }, 1));
        store
            .write(|w| w.revise_constraint(1, 1, "Không margin, kể cả T+0"))
            .unwrap();
        let conflict = store.write(|w| w.revise_constraint(1, 1, "x")).unwrap_err();
        assert_eq!(
            conflict.message,
            "Ràng buộc #1 vừa được sửa ở nơi khác (đang ở bản 2, form đọc bản 1)."
        );
        assert!(
            matches!(conflict.current.as_deref(), Some(Current::Constraint(c)) if c.text.ends_with("T+0"))
        );
        add(ConstraintKind::Style, "Trả lời ngắn").unwrap();
        assert_eq!(set(), 2);
        let long = "a".repeat(200);
        for _ in 0..7 {
            add(ConstraintKind::Constraint, &long).unwrap();
        }
        assert_eq!(
            add(ConstraintKind::Constraint, &long).unwrap_err().kind,
            ErrorKind::Limit
        );
        assert_eq!(
            store.write(|w| w.revise_constraint(3, 1, "a")).unwrap().version,
            2
        );
        store.write(|w| w.delete_constraint(1, 2)).unwrap();
        assert_eq!(store.read(|r| r.constraint(1)).unwrap(), Some(Entry::Deleted));
        assert_eq!(
            store.write(|w| w.delete_constraint(1, 2)).unwrap_err().message,
            "Ràng buộc #1 đã bị xoá."
        );
        assert_eq!(
            (
                store.read(|r| r.constraint(99)).unwrap(),
                store.write(|w| w.delete_constraint(99, 1)).unwrap_err().kind
            ),
            (None, ErrorKind::NotFound)
        );
        // The number is not given out again.
        assert_eq!(add(ConstraintKind::Constraint, "mới").unwrap().id, 10);
    }
}
