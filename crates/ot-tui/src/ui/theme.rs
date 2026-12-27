//! Green is the app's own: the mark, focus, work in progress, and what rises. Red falls or failed, amber waits for
//! the user, blue is the mode; each also has a sign or a word. The terminal layer brings the colours down to 256 or
//! 16 where it has to.

use ratatui::style::{Color, Modifier, Style};

const fn hex(rgb: u32) -> Color {
    Color::Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const BG: Color = hex(0x090E14);
/// Inside the input box.
pub const BG2: Color = hex(0x0C131B);
/// The tray that menus open in.
pub const PANEL: Color = hex(0x0D151D);
/// The user's own words, and the row under the cursor.
pub const RAISED: Color = hex(0x17222E);
pub const RULE: Color = hex(0x263545);
pub const TX: Color = hex(0xDEE6EE);
pub const TX2: Color = hex(0xA2B0BF);
/// Still 5.2 to 1 on every ground.
pub const TX3: Color = hex(0x8091A6);
/// The mark, cursor, links, focus, work in progress.
pub const ACCENT: Color = hex(0x3FC983);
/// Ceiling, and nothing else.
pub const TRAN: Color = hex(0xD596FF);
/// Up; and a tick, beside its sign.
pub const TANG: Color = hex(0x3FC983);
/// Reference; what waits for the user.
pub const THAM: Color = hex(0xE8BE55);
/// Down; errors, beside their word.
pub const GIAM: Color = hex(0xEE7272);
/// Floor, and nothing else.
pub const SAN: Color = hex(0x4AD9E4);

/// The permission mode.
pub const BLUE: Color = hex(0x8FB2FF);
/// Tickers in a table or a row.
pub const NAME: Color = hex(0x8FD9B4);
/// Parts of one whole: system prompt, tools, context, history, this turn.
pub const PARTS: [Color; 5] = [hex(0x7FA8D8), hex(0xB79BE0), hex(0x5FB8C0), ACCENT, THAM];
/// Series of a chart: never the board's green and red, or two tickers read as "one up, one down".
pub const SERIES: [Color; 7] = [BLUE, THAM, hex(0xF59E5B), hex(0xB8A1FF), SAN, hex(0x9AE6B4), TX2];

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
    let on = rgb.map(|v| u32::from(v - low) * 100 > u32::from(level - low) * 55);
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
        assert_eq!(Depth::Indexed.show(BG), Depth::Indexed.show(BG));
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
    }
}
