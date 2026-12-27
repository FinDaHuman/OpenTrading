//! Thin dotted lines beside the conversation, never behind it. They have the shape of a market and carry no number;
//! they move slowly, and faster while something works.

use super::theme::{self, mix};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Sixty closes of an index, from its lowest to its highest.
const SHAPE: [u8; 60] = [
    82, 90, 93, 90, 83, 81, 74, 73, 66, 63, 66, 58, 60, 83, 93, 100, 95, 94, 96, 91, 84, 69, 63, 80, 84, 76,
    71, 85, 87, 81, 81, 82, 77, 65, 58, 58, 62, 57, 29, 41, 40, 52, 49, 39, 44, 43, 35, 50, 50, 44, 45, 43,
    43, 38, 36, 23, 24, 17, 0, 1,
];

/// Where a line lies, in dots for every hundred rows of dots; its speed; its strength.
const LINES: [(f64, f64, f64, f64); 3] = [
    (14.0, 32.0, 3.2, 0.68),
    (44.0, 21.0, 2.1, 0.46),
    (64.0, 24.0, 1.5, 0.34),
];

/// The height of the line at `x`, 0 to 1: the shape there and back again, without a seam.
fn height(x: f64) -> f64 {
    let last = (SHAPE.len() - 1) as f64;
    let at = x.rem_euclid(last * 2.0);
    let at = if at < last { at } else { last * 2.0 - at };
    let i = (at as usize).min(SHAPE.len() - 2);
    let (a, b) = (f64::from(SHAPE[i]), f64::from(SHAPE[i + 1]));
    (a + (b - a) * (at - i as f64)) / 100.0
}

/// How visible a line is there: not at all inside `clear`, and more with every cell away from it.
fn light(clear: Rect, x: u16, y: u16) -> f64 {
    let away = |v: u16, from: u16, to: u16| f64::from(from.saturating_sub(v).max((v + 1).saturating_sub(to)));
    let wide = away(x, clear.x, clear.right());
    let tall = away(y, clear.y, clear.bottom()) * 2.2;
    ((wide.max(tall) - 1.0) / 8.0).clamp(0.0, 1.0)
}

/// Draws over `area`, which is empty still, around `clear`. `at`: seconds the lines have moved. They hang from the
/// whole window, so that a menu that opens covers them and moves nothing.
pub fn draw(area: Rect, clear: Rect, at: f64, buffer: &mut Buffer) {
    let dots = f64::from(buffer.area.height) * 4.0;
    for (n, (top, tall, speed, strength)) in LINES.into_iter().enumerate() {
        let color = if n == 0 { theme::ACCENT } else { theme::BLUE };
        let y_of = |x: u32| {
            let along = f64::from(x) * 0.32 + at * speed + n as f64 * 23.0;
            ((top + (1.0 - height(along)) * tall) / 100.0 * dots) as u32
        };
        let mut before = y_of(0);
        for x in 0..area.width {
            // The dots of this column, by row: a steep stretch fills more than one.
            let mut cells: Vec<(u16, u32)> = Vec::new();
            for half in 0..2 {
                let y = y_of(u32::from(x) * 2 + half);
                let (from, to) = if y > before {
                    (before + 1, y)
                } else {
                    (y, before.max(y + 1) - 1)
                };
                for dot in from.min(to)..=to {
                    let bit = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]][dot as usize % 4]
                        [half as usize];
                    let row = (dot / 4) as u16;
                    match cells.iter_mut().find(|c| c.0 == row) {
                        Some(cell) => cell.1 |= bit,
                        None => cells.push((row, bit)),
                    }
                }
                before = y;
            }
            let plain = !super::glyph::has_dots();
            for (row, bits) in cells.into_iter().filter(|c| c.0 < area.height) {
                let (x, y) = (area.x + x, area.y + row);
                let light = light(clear, x, y);
                if light <= 0.02 {
                    continue;
                }
                // Without braille every one is the same small dot.
                if let Some(symbol) = char::from_u32(0x2800 + bits).map(|c| if plain { '·' } else { c }) {
                    buffer[(x, y)]
                        .set_char(symbol)
                        .set_fg(mix(theme::BG, color, strength * light));
                }
            }
        }
    }
}

/// Part of the way from one place to another.
pub fn between(a: Rect, b: Rect, t: f64) -> Rect {
    let t = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let one = |a: u16, b: u16| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u16;
    let (x, y) = (one(a.x, b.x), one(a.y, b.y));
    Rect {
        x,
        y,
        width: one(a.right(), b.right()) - x,
        height: one(a.bottom(), b.bottom()) - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_where_the_words_are() {
        let area = Rect::new(0, 0, 120, 36);
        for clear in [Rect::new(16, 0, 88, 36), Rect::new(20, 7, 80, 20)] {
            for at in [0.0, 7.3, 400.0] {
                let mut buffer = Buffer::empty(area);
                draw(area, clear, at, &mut buffer);
                let drawn = |x: u16, y: u16| buffer[(x, y)].symbol() != " ";
                let all = || area.positions().filter(|p| drawn(p.x, p.y));
                assert!(all().count() > 20 && !all().any(|p| clear.contains(p)));
            }
        }
        assert_eq!(
            between(Rect::new(20, 7, 80, 20), Rect::new(16, 0, 88, 36), 1.0),
            Rect::new(16, 0, 88, 36)
        );
    }
}
