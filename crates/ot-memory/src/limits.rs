//! Size limits, in one table. Lengths are counted in user-perceived characters (grapheme clusters, after
//! NFC), so "Hòa Phát" is 8 whatever keyboard typed it. Over a limit, a save is refused; nothing is ever cut.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// Constraints go into every request, sub-agents included, and are never cut.
    ConstraintItem,
    /// Total of active constraints, reserved in every request's budget.
    ConstraintTotal,
    /// Presentation style shares the system prompt with constraints.
    StyleTotal,
    /// The thesis line is injected as a labelled block when its subject is in focus.
    ThesisText,
    /// Detail is read on demand through memory_read, never injected.
    ThesisDetail,
    /// Each 'wrong if' condition is checked one by one in an answer.
    ThesisConditions,
    /// One checkable condition per line.
    ThesisCondition,
    /// Titles are listed in the index on every request.
    LessonTitle,
    /// The summary must carry the rule and its exceptions when read quickly.
    LessonSummary,
    /// Read with the summary, so the same size.
    LessonExceptions,
    /// Read on demand through memory_read.
    LessonDetail,
    /// Tags only filter the /memory list.
    LessonTags,
    /// A tag is a word or two.
    LessonTag,
    /// A lesson for a whole sector names the sector subject, not each of its tickers.
    LessonAppliesTo,
    /// One line: what was done.
    DecisionAction,
    /// The user's own reasoning, kept on this machine only.
    DecisionReason,
    /// Same room as the reason.
    DecisionExpectation,
    /// Same room as the reason.
    DecisionChangeMind,
    /// Long enough for a sector name such as 'Bất động sản khu công nghiệp'.
    Alias,
}

impl Limit {
    pub fn max(self) -> usize {
        match self {
            Self::ConstraintItem => 200,
            Self::ConstraintTotal => 1_500,
            Self::StyleTotal => 1_000,
            Self::ThesisText => 350,
            Self::ThesisDetail | Self::LessonDetail => 4_000,
            Self::ThesisConditions => 8,
            Self::ThesisCondition => 160,
            Self::LessonTitle | Self::DecisionAction => 120,
            Self::LessonSummary | Self::LessonExceptions => 320,
            Self::LessonTags => 10,
            Self::LessonTag | Self::Alias => 40,
            Self::LessonAppliesTo => 20,
            Self::DecisionReason | Self::DecisionExpectation | Self::DecisionChangeMind => 2_000,
        }
    }
}

/// Characters as a reader counts them: an emoji with a skin tone is 1, a decomposed "à" is 1.
pub fn count_chars(text: &str) -> usize {
    text.nfc().collect::<String>().graphemes(true).count()
}
