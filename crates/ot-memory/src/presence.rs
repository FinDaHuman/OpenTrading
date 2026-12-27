//! Which versions a block in a session's history still has in the store: it only decides whether the block is
//! masked, and nothing read here goes to a model or a file. It reads what the gate never returns (older thesis
//! versions, retired names), since a block may be any version and carries the name the subject had when it was
//! sent. Decisions are never read.

use crate::error::StoreError;
use crate::open::{all, first};
use crate::theses::{parse_list, version};
use crate::types::{Entry, ThesisVersion};
use rusqlite::Connection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresenceRef {
    Lesson {
        id: i64,
        version: i64,
    },
    /// The name exactly as the block's label printed it.
    Thesis {
        name: String,
        version: i64,
    },
}

/// Content of a live version, or the proof that it was deleted: its row is still there and marked (numbers are
/// never given out again). A version the store has no row for is neither: this may not be the store that
/// wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Present {
    Lesson {
        title: String,
        summary: String,
        exceptions: Option<String>,
        detail: Option<String>,
        tags: Vec<String>,
    },
    Thesis(ThesisVersion),
    Deleted,
}

/// What each reference has in the store; a name used by several subjects may have several. `printed`: how a
/// label prints a name.
pub(crate) fn read(
    db: &Connection,
    refs: &[PresenceRef],
    printed: impl Fn(&str) -> String,
) -> Result<Vec<Vec<Present>>, StoreError> {
    let names: Vec<(i64, String)> = all(
        db,
        "SELECT subject_id, alias FROM subject_aliases ORDER BY subject_id, id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let names: Vec<(i64, String)> = names.into_iter().map(|(id, name)| (id, printed(&name))).collect();
    let mut out = Vec::new();
    for wanted in refs {
        let mut found = Vec::new();
        match wanted {
            PresenceRef::Lesson { id, version } => {
                let sql = "SELECT l.deleted_at IS NOT NULL, v.title, v.summary, v.exceptions, v.detail, v.tags FROM lessons l
                    JOIN lesson_versions v ON v.lesson_id = l.id WHERE l.id = ? AND v.version = ?";
                let row = first(db, sql, [id, version], |r| {
                    let deleted: bool = r.get(0)?;
                    if deleted {
                        return Ok(None);
                    }
                    Ok(Some((
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get::<_, Option<String>>(5)?,
                    )))
                })?;
                match row {
                    None => {}
                    Some(None) => found.push(Present::Deleted),
                    Some(Some((title, summary, exceptions, detail, tags))) => {
                        found.push(Present::Lesson {
                            title,
                            summary,
                            exceptions,
                            detail,
                            tags: parse_list(tags.as_deref())?,
                        });
                    }
                }
            }
            PresenceRef::Thesis { name, version: at } => {
                let mut subjects: Vec<i64> = names
                    .iter()
                    .filter(|(_, n)| n == name)
                    .map(|(id, _)| *id)
                    .collect();
                subjects.dedup();
                for subject in subjects {
                    match version(db, subject, *at)? {
                        None => {}
                        Some(Entry::Deleted) => found.push(Present::Deleted),
                        Some(Entry::Live(thesis)) => found.push(Present::Thesis(thesis)),
                    }
                }
            }
        }
        out.push(found);
    }
    Ok(out)
}
