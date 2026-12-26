//! What every screen is drawn with. Nothing here knows the app.

pub mod bar;
pub mod chart;
pub mod clock;
pub mod editor;
pub mod highlight;
pub mod key;
pub mod links;
pub mod markdown;
pub mod picker;
pub mod stream;
pub mod term;
pub mod text;
pub mod theme;

use ratatui::text::Line;

/// A row of the conversation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub line: Line<'static>,
    /// Cells at the left that are decoration: a copy leaves them out.
    pub gutter: usize,
    /// It goes on the row above: the text between them when copied.
    pub joins: Option<&'static str>,
}

impl From<Line<'static>> for Row {
    fn from(line: Line<'static>) -> Self {
        Self {
            line,
            ..Self::default()
        }
    }
}
