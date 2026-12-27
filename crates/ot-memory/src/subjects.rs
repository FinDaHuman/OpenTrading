//! Subjects have a number; a ticker code is only an alias with a history: a renamed code is a new alias on the
//! same subject. Lookups ignore case.

use crate::error::{ErrorKind, StoreError};
use crate::limits::Limit;
use crate::open::{Reader, Writer, all, first};
use crate::text::required_text;
use crate::types::{Alias, Subject, SubjectInput, SubjectKind};
use rusqlite::{Connection, params};
use unicode_normalization::UnicodeNormalization;

/// How aliases are compared.
pub fn alias_key(alias: &str) -> String {
    alias.nfc().collect::<String>().trim().to_uppercase()
}

/// The alias in use that was added last: after a rename, the new code.
pub(crate) fn display_of(db: &Connection, id: i64) -> Result<String, StoreError> {
    let sql = "SELECT alias FROM subject_aliases WHERE subject_id = ? AND retired_at IS NULL ORDER BY id DESC LIMIT 1";
    Ok(first(db, sql, [id], |r| r.get(0))?.unwrap_or_default())
}

pub(crate) fn find(db: &Connection, id: i64) -> Result<Option<Subject>, StoreError> {
    let sql = "SELECT kind, sector_id, uppercase_only, last_version, current_version, thesis_state, thesis_state_at FROM subjects WHERE id = ?";
    let row = |r: &rusqlite::Row| {
        Ok(Subject {
            id,
            kind: r.get(0)?,
            display: String::new(),
            aliases: Vec::new(),
            sector_id: r.get(1)?,
            uppercase_only: r.get(2)?,
            last_version: r.get(3)?,
            current_version: r.get(4)?,
            thesis_state: r.get(5)?,
            thesis_state_at: r.get(6)?,
        })
    };
    let Some(mut subject) = first(db, sql, [id], row)? else {
        return Ok(None);
    };
    let sql = "SELECT alias, added_at, retired_at FROM subject_aliases WHERE subject_id = ? ORDER BY id";
    subject.aliases = all(db, sql, [id], |r| {
        Ok(Alias {
            alias: r.get(0)?,
            added_at: r.get(1)?,
            retired_at: r.get(2)?,
        })
    })?;
    subject.display = display_of(db, id)?;
    Ok(Some(subject))
}

pub(crate) fn require(db: &Connection, id: i64) -> Result<Subject, StoreError> {
    find(db, id)?.ok_or_else(|| StoreError::new(ErrorKind::NotFound, format!("Không có chủ đề #{id}.")))
}

fn owner(db: &Connection, key: &str) -> Result<Option<i64>, StoreError> {
    first(
        db,
        "SELECT subject_id FROM subject_aliases WHERE alias_key = ? AND retired_at IS NULL",
        [key],
        |r| r.get(0),
    )
}

fn insert_alias(db: &Connection, subject: i64, alias: &str, at: &str) -> Result<(), StoreError> {
    let text = required_text("bí danh", alias, Limit::Alias)?;
    let key = alias_key(&text);
    match owner(db, &key)? {
        Some(owner) if owner == subject => return Ok(()),
        Some(owner) => {
            let message = format!(
                "Bí danh «{text}» đang thuộc chủ đề #{owner} ({}).",
                display_of(db, owner)?
            );
            return Err(StoreError::new(ErrorKind::AliasTaken, message));
        }
        None => {}
    }
    let sql = "INSERT INTO subject_aliases (subject_id, alias, alias_key, added_at) VALUES (?, ?, ?, ?)";
    db.execute(sql, params![subject, text, key, at])?;
    Ok(())
}

impl Reader<'_> {
    pub fn subjects(&self) -> Result<Vec<Subject>, StoreError> {
        let db = self.db;
        let ids: Vec<i64> = all(db, "SELECT id FROM subjects ORDER BY id", [], |r| r.get(0))?;
        Ok(ids
            .into_iter()
            .map(|id| find(db, id))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect())
    }

    pub fn subject(&self, id: i64) -> Result<Option<Subject>, StoreError> {
        let db = self.db;
        find(db, id)
    }

    /// Aliases in use only, case ignored: "hpg" finds HPG.
    pub fn subject_by_alias(&self, alias: &str) -> Result<Option<Subject>, StoreError> {
        let db = self.db;
        owner(db, &alias_key(alias))?.map_or(Ok(None), |id| find(db, id))
    }
}

impl Writer<'_> {
    pub fn create_subject(&self, input: &SubjectInput) -> Result<i64, StoreError> {
        let at = self.at;
        let db = self.db;
        if let Some(sector) = input.sector_id
            && (require(db, sector)?.kind != SubjectKind::Sector || input.kind != SubjectKind::Ticker)
        {
            let message = "Chỉ chủ đề loại mã mới thuộc một ngành, và ngành phải là chủ đề loại ngành.";
            return Err(StoreError::new(ErrorKind::Invalid, message));
        }
        let sql = "INSERT INTO subjects (kind, sector_id, uppercase_only, created_at) VALUES (?, ?, ?, ?)";
        db.execute(
            sql,
            params![input.kind, input.sector_id, input.uppercase_only, at],
        )?;
        let id = db.last_insert_rowid();
        insert_alias(db, id, &input.alias, at)?;
        Ok(id)
    }

    pub fn add_alias(&self, subject: i64, alias: &str) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        require(db, subject)?;
        insert_alias(db, subject, alias, at)
    }

    pub fn retire_alias(&self, subject: i64, alias: &str) -> Result<(), StoreError> {
        let at = self.at;
        let db = self.db;
        require(db, subject)?;
        let sql = "SELECT id, alias_key FROM subject_aliases WHERE subject_id = ? AND retired_at IS NULL";
        let used: Vec<(i64, String)> = all(db, sql, [subject], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let key = alias_key(alias);
        // Not quoted: this text never went through the input checks.
        let missing = || {
            StoreError::new(
                ErrorKind::NotFound,
                format!("Chủ đề #{subject} không có bí danh đang dùng như vừa nhập."),
            )
        };
        let (id, _) = used.iter().find(|(_, k)| *k == key).ok_or_else(missing)?;
        if used.len() == 1 {
            return Err(StoreError::new(
                ErrorKind::Invalid,
                "Chủ đề phải còn ít nhất một bí danh đang dùng.",
            ));
        }
        db.execute(
            "UPDATE subject_aliases SET retired_at = ? WHERE id = ?",
            params![at, id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};

    #[test]
    fn a_renamed_code_stays_the_same_subject() {
        ot_golden::check_plain("core/memory/store/subjects", "aliasKey", |a| {
            alias_key(a[0].as_str().unwrap()).into()
        });
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("memory.db"), Options::default()).unwrap();
        let make = |kind, alias: &str, sector_id| {
            store.write(|w| {
                w.create_subject(&SubjectInput {
                    kind,
                    alias: alias.into(),
                    sector_id,
                    uppercase_only: false,
                })
            })
        };
        let steel = make(SubjectKind::Sector, "Thép", None).unwrap();
        let id = make(SubjectKind::Ticker, "HSG", Some(steel)).unwrap();
        let taken = make(SubjectKind::Ticker, "hsg", None).unwrap_err();
        assert_eq!(taken.message, "Bí danh «hsg» đang thuộc chủ đề #2 (HSG).");
        assert_eq!(
            make(SubjectKind::Sector, "x", Some(steel)).unwrap_err().kind,
            ErrorKind::Invalid
        );
        assert_eq!(
            make(SubjectKind::Ticker, "x", Some(id)).unwrap_err().kind,
            ErrorKind::Invalid
        );
        store.write(|w| w.add_alias(id, "HSGX")).unwrap();
        store.write(|w| w.add_alias(id, "hsgx")).unwrap();
        store.write(|w| w.retire_alias(id, "hsg")).unwrap();
        let s = store.read(|r| r.subject_by_alias("hsgx")).unwrap().unwrap();
        assert_eq!(
            (s.display.as_str(), s.aliases.len(), s.sector_id),
            ("HSGX", 2, Some(steel))
        );
        assert_eq!(store.read(|r| r.subject_by_alias("HSG")).unwrap(), None);
        assert_eq!(
            store.write(|w| w.retire_alias(id, "HSGX")).unwrap_err().kind,
            ErrorKind::Invalid
        );
        assert_eq!(
            store.write(|w| w.retire_alias(id, "sk-abc")).unwrap_err().message,
            "Chủ đề #2 không có bí danh đang dùng như vừa nhập."
        );
        // A failed step leaves nothing behind.
        assert_eq!(store.read(|r| r.subjects()).unwrap().len(), 2);
    }
}
