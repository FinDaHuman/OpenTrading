//! Colours of the Vietnamese price board on a night-blue ground: green up, red down, yellow reference, purple
//! ceiling, cyan floor. The terminal layer brings them down to 256 or 16 colours where it has to.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

const fn hex(rgb: u32) -> Color {
    Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const BG: Color = hex(0x070C12);
pub const BG2: Color = hex(0x0C131C);
pub const PANEL: Color = hex(0x101923);
pub const PANEL2: Color = hex(0x0A1017);
/// The row under the cursor.
pub const PICKED: Color = hex(0x1A2836);
pub const RULE: Color = hex(0x22303F);
pub const TX: Color = hex(0xDCE5EF);
pub const TX2: Color = hex(0x93A3B5);
pub const TX3: Color = hex(0x64758A);
/// Ceiling.
pub const TRAN: Color = hex(0xC87BF0);
/// Up; the brand's colour.
pub const TANG: Color = hex(0x35D07F);
/// Reference; waiting for the user.
pub const THAM: Color = hex(0xEFC442);
/// Down; errors.
pub const GIAM: Color = hex(0xF26464);
/// Floor.
pub const SAN: Color = hex(0x3FD0DE);

/// The brand's gradient.
pub const BRAND: [Color; 3] = [hex(0x2FE08A), hex(0x35CFC0), hex(0x4AA8FF)];
/// Work in progress.
pub const WORK: [Color; 4] = [hex(0xEFC442), hex(0xF59E5B), hex(0xC87BF0), hex(0x4AA8FF)];
/// Series of a chart: never the board's green and red, or two tickers read as "one up, one down".
pub const SERIES: [Color; 7] = [SAN, THAM, TRAN, hex(0x6FA8FF), hex(0xF59E5B), hex(0x9AE6B4), TX2];

pub fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

pub fn bold(color: Color) -> Style {
    fg(color).add_modifier(Modifier::BOLD)
}

fn parts(color: Color) -> [f64; 3] {
    if let Color::Rgb(r, g, b) = color {
        [r, g, b].map(f64::from)
    } else {
        [0.0; 3]
    }
}

/// `t` from 0 (`a`) to 1 (`b`).
pub fn mix(a: Color, b: Color, t: f64) -> Color {
    let (a, b, t) = (parts(a), parts(b), t.clamp(0.0, 1.0));
    let at = |i: usize| (a[i] + (b[i] - a[i]) * t).round() as u8;
    Color::Rgb(at(0), at(1), at(2))
}

/// A colour of a gradient, `t` from 0 to 1.
pub fn along(stops: &[Color], t: f64) -> Color {
    let last = stops.len() - 1;
    let at = t.clamp(0.0, 1.0) * last as f64;
    let i = (at as usize).min(last.saturating_sub(1));
    mix(stops[i], stops[(i + 1).min(last)], at - i as f64)
}

/// The same, running round: 1 joins 0 again.
pub fn around(stops: &[Color], t: f64) -> Color {
    let t = t.rem_euclid(1.0) * 2.0;
    along(stops, if t > 1.0 { 2.0 - t } else { t })
}

/// One span per letter, coloured along the gradient.
pub fn gradient(text: &str, stops: &[Color], style: Style) -> Vec<Span<'static>> {
    let count = text.chars().count().max(2) - 1;
    let letter =
        |(i, c): (usize, char)| Span::styled(c.to_string(), style.fg(along(stops, i as f64 / count as f64)));
    text.chars().enumerate().map(letter).collect()
}

/// A light passing over the text, for the work in progress. `t` in seconds.
pub fn shimmer(text: &str, base: Color, light: Color, t: f64) -> Vec<Span<'static>> {
    let count = text.chars().count() as f64;
    let at = (t * 16.0) % (count + 24.0) - 6.0;
    let letter = |(i, c): (usize, char)| {
        let near = (1.0 - (i as f64 - at).abs() / 5.0).max(0.0);
        Span::styled(c.to_string(), bold(mix(base, light, near * near)))
    };
    text.chars().enumerate().map(letter).collect()
}

/// What the terminal can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    True,
    Indexed,
    Basic,
}

impl Depth {
    pub fn of(env: impl Fn(&str) -> Option<String>) -> Self {
        let has = |name: &str| env(name).is_some_and(|v| !v.is_empty());
        let term = env("TERM").unwrap_or_default();
        let color = env("COLORTERM").unwrap_or_default();
        if color.contains("truecolor")
            || color.contains("24bit")
            || has("WT_SESSION")
            || term.contains("direct")
        {
            Self::True
        } else if matches!(term.as_str(), "linux" | "dumb" | "ansi" | "vt100") {
            Self::Basic
        } else if cfg!(windows)
            || matches!(
                env("TERM_PROGRAM").as_deref(),
                Some("iTerm.app" | "WezTerm" | "ghostty" | "vscode")
            )
            || term.contains("kitty")
            || term.contains("alacritty")
        {
            // Every console of Windows 10 and later; the others say so only through their name.
            Self::True
        } else {
            Self::Indexed
        }
    }

    pub fn show(self, color: Color) -> Color {
        let Color::Rgb(r, g, b) = color else {
            return color;
        };
        match self {
            Self::True => color,
            Self::Indexed => indexed([r, g, b]),
            Self::Basic => basic([r, g, b]),
        }
    }
}

fn far(a: [u8; 3], b: [u8; 3]) -> u32 {
    let one = |i: usize| (i32::from(a[i]) - i32::from(b[i])).pow(2) as u32;
    one(0) * 3 + one(1) * 4 + one(2) * 2
}

/// The nearest of the colour cube and the grey ramp.
fn indexed(rgb: [u8; 3]) -> Color {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| (0..6).min_by_key(|i| STEPS[*i].abs_diff(v)).unwrap_or(0);
    let cube = rgb.map(near);
    let level = (u32::from(rgb[0]) + u32::from(rgb[1]) + u32::from(rgb[2])) / 3;
    let grey = level.saturating_sub(3).div_euclid(10).min(23) as u8;
    let ramp = [8 + 10 * grey; 3];
    if far(rgb, ramp) < far(rgb, cube.map(|i| STEPS[i])) {
        Color::Indexed(232 + grey)
    } else {
        Color::Indexed((16 + 36 * cube[0] + 6 * cube[1] + cube[2]) as u8)
    }
}

fn basic(rgb: [u8; 3]) -> Color {
    let level = rgb.iter().copied().max().unwrap_or(0);
    let low = rgb.iter().copied().min().unwrap_or(0);
    if level < 48 {
        return Color::Black;
    }
    if level - low < 60 {
        return if level > 190 {
            Color::White
        } else if level > 110 {
            Color::Gray
        } else {
            Color::DarkGray
        };
    }
    let on = rgb.map(|v| v > low + (level - low) / 2);
    match on {
        [true, false, false] => Color::LightRed,
        [false, true, false] => Color::LightGreen,
        [true, true, false] => Color::LightYellow,
        [false, false, true] => Color::LightBlue,
        [true, false, true] => Color::LightMagenta,
        _ => Color::LightCyan,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_on_poorer_terminals() {
        let env = |set: &[(&str, &str)]| {
            let set: Vec<(String, String)> = set.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect();
            Depth::of(move |name| set.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
        };
        assert_eq!(
            env(&[("TERM", "xterm-256color"), ("COLORTERM", "truecolor")]),
            Depth::True
        );
        assert_eq!(env(&[("TERM", "linux")]), Depth::Basic);
        assert_eq!(Depth::Indexed.show(Color::Rgb(255, 0, 0)), Color::Indexed(196));
        assert_eq!(Depth::Indexed.show(BG), Color::Indexed(232));
        // The board keeps its colours apart even with sixteen.
        let board = [TANG, GIAM, THAM, TRAN, SAN].map(|c| Depth::Basic.show(c));
        assert_eq!(
            board,
            [
                Color::LightGreen,
                Color::LightRed,
                Color::LightYellow,
                Color::LightMagenta,
                Color::LightCyan
            ]
        );
        assert_eq!(
            (Depth::Basic.show(BG), Depth::Basic.show(TX)),
            (Color::Black, Color::White)
        );
        assert_eq!(along(&[BG, TX], 1.0), TX);
        assert_eq!(around(&[BG, TX], 1.0), BG);
    }
}
