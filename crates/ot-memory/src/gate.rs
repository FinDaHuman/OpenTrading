//! What model-facing code may read, each purpose with its own shape. Deleted entries never come out, and
//! nothing here writes.

use crate::constraints;
use crate::error::StoreError;
use crate::lessons;
use crate::open::{Store, all};
use crate::subjects::{display_of, find};
use crate::theses::current;
use crate::types::{ConstraintKind, ConstraintVersion, ThesisState};
use rusqlite::Connection;
use std::sync::Arc;

/// A thesis in the index: its name, its sector's and its state, so a refuted one is not taken for a live one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexThesis {
    pub subject_id: i64,
    pub display: String,
    pub sector_display: Option<String>,
    pub state: ThesisState,
}

/// The names of a subject that has a thesis, compared with what the user typed, never shown. Retired names
/// only tell which subject a block sent under an old code belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchEntry {
    pub subject_id: i64,
    pub aliases: Vec<String>,
    pub past_aliases: Vec<String>,
    pub uppercase_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockThesis {
    pub subject_id: i64,
    pub display: String,
    pub sector_id: Option<i64>,
    pub version: i64,
    pub text: String,
    pub conditions: Vec<String>,
    pub review_by: Option<String>,
    pub state: ThesisState,
    pub valid_from: String,
    /// Only from [`Gate::read_thesis`].
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadLesson {
    pub id: i64,
    pub version: i64,
    pub title: String,
    pub summary: String,
    pub applies_to: Vec<String>,
    pub exceptions: Option<String>,
    pub detail: Option<String>,
    pub tags: Vec<String>,
    pub created_at: String,
}

/// Every agent's constraints, whole.
pub(crate) fn constraint_lines(db: &Connection) -> Result<Vec<ConstraintVersion>, StoreError> {
    constraints::active(db, ConstraintKind::Constraint)
}

fn with_thesis(db: &Connection) -> Result<Vec<i64>, StoreError> {
    all(
        db,
        "SELECT id FROM subjects WHERE current_version IS NOT NULL ORDER BY id",
        [],
        |r| r.get(0),
    )
}

#[derive(Clone)]
pub struct Gate(Arc<Store>);

impl Gate {
    pub fn new(store: Arc<Store>) -> Self {
        Self(store)
    }

    pub fn changed(&self) -> Result<bool, StoreError> {
        self.0.changed()
    }

    /// How the user wants answers to look: the main agent's only.
    pub fn styles(&self) -> Result<Vec<ConstraintVersion>, StoreError> {
        self.0.read(|r| r.constraints(ConstraintKind::Style))
    }

    pub fn index_theses(&self) -> Result<Vec<IndexThesis>, StoreError> {
        self.0.read(|r| {
            let db = r.db;
            let mut out = Vec::new();
            for id in with_thesis(db)? {
                let Some(s) = find(db, id)? else { continue };
                let sector_display = s.sector_id.map(|id| display_of(db, id)).transpose()?;
                out.push(IndexThesis {
                    subject_id: id,
                    display: s.display,
                    sector_display,
                    state: s.thesis_state,
                });
            }
            Ok(out)
        })
    }

    /// Number and title.
    pub fn index_lessons(&self) -> Result<Vec<(i64, String)>, StoreError> {
        Ok(self
            .0
            .read(|r| r.lessons())?
            .into_iter()
            .map(|l| (l.id, l.title))
            .collect())
    }

    pub fn matches(&self) -> Result<Vec<MatchEntry>, StoreError> {
        self.0.read(|r| {
            let db = r.db;
            let mut out = Vec::new();
            for id in with_thesis(db)? {
                let Some(s) = find(db, id)? else { continue };
                let (used, past): (Vec<_>, Vec<_>) =
                    s.aliases.into_iter().partition(|a| a.retired_at.is_none());
                let names = |list: Vec<crate::types::Alias>| list.into_iter().map(|a| a.alias).collect();
                out.push(MatchEntry {
                    subject_id: id,
                    aliases: names(used),
                    past_aliases: names(past),
                    uppercase_only: s.uppercase_only,
                });
            }
            Ok(out)
        })
    }

    /// The current thesis of each of these subjects that has one, without its detail.
    pub fn blocks(&self, subjects: &[i64]) -> Result<Vec<BlockThesis>, StoreError> {
        let theses = subjects
            .iter()
            .map(|id| self.read_thesis(*id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(theses
            .into_iter()
            .flatten()
            .map(|t| BlockThesis { detail: None, ..t })
            .collect())
    }

    /// With its detail: the model asked for it.
    pub fn read_thesis(&self, subject: i64) -> Result<Option<BlockThesis>, StoreError> {
        self.0.read(|r| {
            let db = r.db;
            let Some(s) = find(db, subject)? else {
                return Ok(None);
            };
            let Some(t) = current(db, &s)? else {
                return Ok(None);
            };
            Ok(Some(BlockThesis {
                subject_id: subject,
                display: s.display,
                sector_id: s.sector_id,
                version: t.version,
                text: t.text,
                conditions: t.conditions,
                review_by: t.review_by,
                state: s.thesis_state,
                valid_from: t.valid_from,
                detail: t.detail,
            }))
        })
    }

    pub fn read_lessons(&self) -> Result<Vec<ReadLesson>, StoreError> {
        self.0.read(|r| {
            let db = r.db;
            let mut out = Vec::new();
            for l in lessons::active(db)? {
                let applies_to = l
                    .applies_to
                    .iter()
                    .map(|id| display_of(db, *id))
                    .collect::<Result<_, _>>()?;
                out.push(ReadLesson {
                    id: l.id,
                    version: l.version,
                    title: l.title,
                    summary: l.summary,
                    applies_to,
                    exceptions: l.exceptions,
                    detail: l.detail,
                    tags: l.tags,
                    created_at: l.created_at,
                });
            }
            Ok(out)
        })
    }
}
