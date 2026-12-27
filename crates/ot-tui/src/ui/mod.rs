//! What every screen is drawn with. Nothing here knows the app.

pub mod bar;
pub mod chart;
pub mod clock;
pub mod editor;
pub mod glyph;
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
    /// The whole row on this ground, past the text's edges.
    pub ground: Option<ratatui::style::Color>,
}

impl From<Line<'static>> for Row {
    fn from(line: Line<'static>) -> Self {
        Self {
            line,
            ..Self::default()
        }
    }
}

/// What is being waited for, after the sign that something works.
pub fn busy(text: &str, now: i64) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::text::Span;
    vec![
        Span::styled(format!("{} ", clock::spinner(now)), theme::fg(theme::XANH)),
        Span::styled(text.to_owned(), theme::fg(theme::TX2)),
    ]
}
