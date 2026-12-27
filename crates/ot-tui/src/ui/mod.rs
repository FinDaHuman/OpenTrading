//! What every screen is drawn with. Nothing here knows the app.

pub mod bar;
pub mod chart;
pub mod clock;
pub mod drift;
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
    /// Wider than the column: it begins this many cells before it.
    pub shift: usize,
}

impl From<Line<'static>> for Row {
    fn from(line: Line<'static>) -> Self {
        Self {
            line,
            ..Self::default()
        }
    }
}

/// Cells of [`wave`].
pub const WAVE: usize = 6;

/// The sign that something works: a small wave where the font has dots, else one turning character.
pub fn wave(now: i64) -> String {
    if !clock::moves() || !glyph::has_dots() {
        return format!("{:<WAVE$}", clock::spinner(now));
    }
    let t = now.rem_euclid(1_000_000) as f64 / 1000.0;
    let dot = |x: usize| {
        ((x as f64 * 0.75 - t * 7.0).sin() * 1.6 + 1.5)
            .round()
            .clamp(0.0, 3.0) as usize
    };
    let cell = |i: usize| {
        let bits = [0x01, 0x02, 0x04, 0x40][dot(i * 2)] | [0x08, 0x10, 0x20, 0x80][dot(i * 2 + 1)];
        char::from_u32(0x2800 + bits).unwrap_or('•')
    };
    (0..WAVE).map(cell).collect()
}

/// Bold words with a light passing over them.
pub fn shine(text: &str, now: i64) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::text::Span;
    use unicode_segmentation::UnicodeSegmentation;
    if !clock::moves() {
        return vec![Span::styled(text.to_owned(), theme::bold(theme::TX))];
    }
    let letters: Vec<&str> = text.graphemes(true).collect();
    let at = (now.rem_euclid(1_000_000) as f64 / 1000.0 * 18.0) % (letters.len() + 16) as f64 - 6.0;
    let one = |(i, letter): (usize, &&str)| {
        let near = (1.0 - (i as f64 - at).abs() / 5.0).max(0.0);
        Span::styled(
            (*letter).to_owned(),
            theme::bold(theme::mix(theme::TX, theme::ACCENT, near * 0.8)),
        )
    };
    letters.iter().enumerate().map(one).collect()
}

/// Works, slowly brighter and darker: for one of many rows.
pub fn pulse(now: i64) -> ratatui::style::Color {
    if !clock::moves() {
        return theme::ACCENT;
    }
    let t = (now.rem_euclid(1_000_000) as f64 / 450.0).sin().abs();
    theme::mix(theme::BG, theme::ACCENT, 0.4 + 0.6 * t)
}

/// What is being waited for, after the sign that something works.
pub fn busy(text: &str, now: i64) -> Vec<ratatui::text::Span<'static>> {
    use ratatui::text::Span;
    vec![
        Span::styled(format!("{} ", clock::spinner(now)), theme::fg(theme::ACCENT)),
        Span::styled(text.to_owned(), theme::fg(theme::TX2)),
    ]
}
