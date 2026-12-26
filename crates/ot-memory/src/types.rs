//! What the store holds. Times are ISO 8601 UTC strings, dates YYYY-MM-DD.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize};

/// An enum stored as a word.
macro_rules! words {
    ($(#[$about:meta])* $name:ident { $($variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $word)] $variant),+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(self.as_str().into())
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($word => Ok(Self::$variant),)+
                    _ => Err(FromSqlError::InvalidType),
                }
            }
        }
    };
}

words!(
    /// How an entry got into the store.
    Source { Manual = "manual", Card = "card", InvestorImport = "investor_import" }
);
words!(ConstraintKind { Constraint = "constraint", Style = "style" });
words!(SubjectKind { Ticker = "ticker", Sector = "sector", Market = "market" });
words!(
    /// `None`: the subject has no thesis.
    ThesisState { None = "none", Watching = "watching", Refuted = "refuted", Closed = "closed" }
);
words!(Confidence { Low = "low", Medium = "medium", High = "high" });

/// An entry read back: its content, or only that it was deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry<T> {
    Live(T),
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConstraintVersion {
    pub id: i64,
    pub kind: ConstraintKind,
    pub version: i64,
    pub text: String,
    pub source: Source,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub alias: String,
    pub added_at: String,
    pub retired_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub id: i64,
    pub kind: SubjectKind,
    /// The alias in use that was added last: a renamed ticker shows its new code.
    pub display: String,
    pub aliases: Vec<Alias>,
    pub sector_id: Option<i64>,
    pub uppercase_only: bool,
    /// Highest thesis version ever issued; never goes down, so a rewritten thesis continues the count.
    pub last_version: i64,
    pub current_version: Option<i64>,
    pub thesis_state: ThesisState,
    pub thesis_state_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThesisVersion {
    pub subject_id: i64,
    pub version: i64,
    pub text: String,
    #[serde(default)]
    pub detail: Option<String>,
    pub conditions: Vec<String>,
    #[serde(default)]
    pub review_by: Option<String>,
    pub valid_from: String,
    #[serde(default)]
    pub valid_to: Option<String>,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LessonVersion {
    pub id: i64,
    pub version: i64,
    pub title: String,
    pub summary: String,
    pub applies_to: Vec<i64>,
    pub exceptions: Option<String>,
    pub detail: Option<String>,
    pub tags: Vec<String>,
    pub source: Source,
    pub created_at: String,
}

/// The thesis version a decision rested on, as the user saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Basis {
    pub version: i64,
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub id: i64,
    pub subject_id: i64,
    pub basis: Option<Basis>,
    /// The constraint-set counter when the decision was written.
    pub constraint_set: i64,
    pub action: String,
    pub reason: String,
    pub expectation: Option<String>,
    pub confidence: Option<Confidence>,
    pub review_on: Option<String>,
    pub change_mind: Option<String>,
    pub source: Source,
    pub created_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: i64,
    pub version: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubjectInput {
    pub kind: SubjectKind,
    pub alias: String,
    pub sector_id: Option<i64>,
    pub uppercase_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThesisInput {
    pub text: String,
    pub detail: Option<String>,
    pub conditions: Vec<String>,
    pub review_by: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LessonInput {
    pub title: String,
    pub summary: String,
    pub applies_to: Vec<i64>,
    pub exceptions: Option<String>,
    pub detail: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DecisionInput {
    pub subject_id: i64,
    /// A decision may have no thesis behind it ("Bán VNM để cơ cấu").
    pub thesis_version: Option<i64>,
    pub action: String,
    pub reason: String,
    pub expectation: Option<String>,
    pub confidence: Option<Confidence>,
    pub review_on: Option<String>,
    pub change_mind: Option<String>,
}
