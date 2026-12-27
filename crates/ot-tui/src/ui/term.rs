//! The real terminal: raw mode, the alternate screen, colours it can show, links, and a way back out that
//! also works after a panic.

use super::glyph::Glyphs;
use super::links;
use super::theme::Depth;
use crossterm::cursor::{Hide, MoveTo, SetCursorStyle, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use ratatui::backend::{Backend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier, Style};
use std::fmt::Write as _;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

static OPEN: AtomicBool = AtomicBool::new(false);
static KEYS: AtomicBool = AtomicBool::new(false);

/// Only presses and drags: a terminal that reports every move floods the app.
#[cfg(unix)]
const MOUSE: [&str; 2] = [
    "\x1b[?1000h\x1b[?1002h\x1b[?1006h",
    "\x1b[?1006l\x1b[?1002l\x1b[?1000l",
];

fn mouse(out: &mut impl Write, on: bool) -> io::Result<()> {
    #[cfg(unix)]
    return out.write_all(MOUSE[usize::from(!on)].as_bytes());
    #[cfg(not(unix))]
    if on {
        execute!(out, crossterm::event::EnableMouseCapture)
    } else {
        execute!(out, crossterm::event::DisableMouseCapture)
    }
}

pub fn enter() -> io::Result<()> {
    #[cfg(windows)]
    crossterm::ansi_support::supports_ansi();
    terminal::enable_raw_mode()?;
    OPEN.store(true, Ordering::SeqCst);
    let mut out = io::stdout();
    execute!(
        out,
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableFocusChange,
        SetCursorStyle::BlinkingBar,
        Hide
    )?;
    mouse(&mut out, true)?;
    // Shift+Enter apart from Enter, where the terminal can tell.
    if terminal::supports_keyboard_enhancement().unwrap_or(false) {
        KEYS.store(true, Ordering::SeqCst);
        execute!(
            out,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
    }
    out.flush()
}

/// Safe to call twice.
pub fn leave() {
    if !OPEN.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = io::stdout();
    if KEYS.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = mouse(&mut out, false);
    let _ = execute!(
        out,
        SetCursorStyle::DefaultUserShape,
        DisableFocusChange,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    );
    let _ = terminal::disable_raw_mode();
    let _ = out.flush();
}

/// A panic on the screen's own thread gives the terminal back first. One in a tool (a PDF no parser reads)
/// is that tool's error and stays off the screen.
pub fn guard_panics() {
    let before = std::panic::take_hook();
    let screen = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == screen {
            leave();
            before(info);
        } else if !OPEN.load(Ordering::SeqCst) {
            before(info);
        }
    }));
}

/// The environment, with what Windows Terminal leaves out when it takes over a console that something else opened.
pub fn env(name: &str) -> Option<String> {
    let value = std::env::var(name).ok();
    if name == "WT_SESSION" && value.is_none() && ot_base::console::is_drawn_by_terminal() {
        return Some("taken over".into());
    }
    value
}

/// Writes ratatui's cells: colours at the terminal's depth, links as OSC 8, each frame in one piece.
pub struct Screen<W: Write> {
    out: W,
    frame: Vec<u8>,
    depth: Depth,
    links: bool,
    pub glyphs: Glyphs,
}

impl<W: Write> Screen<W> {
    pub fn new(out: W, depth: Depth, links: bool) -> Self {
        Self {
            out,
            frame: Vec::new(),
            depth,
            links,
            glyphs: Glyphs::Full,
        }
    }

    /// Bytes of the app's own, such as a notification.
    pub fn raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.out.flush()
    }

    fn sgr(&self, cell: &Cell) -> String {
        let mut out = "\x1b[0".to_owned();
        let modifier = cell.modifier;
        for (flag, code) in [
            (Modifier::BOLD, 1),
            (Modifier::DIM, 2),
            (Modifier::ITALIC, 3),
            (Modifier::UNDERLINED, 4),
            (Modifier::REVERSED, 7),
            (Modifier::CROSSED_OUT, 9),
        ] {
            if modifier.contains(flag) {
                let _ = write!(out, ";{code}");
            }
        }
        for (color, base) in [(cell.fg, 30), (cell.bg, 40)] {
            let _ = match self.depth.show(color) {
                Color::Reset => Ok(()),
                Color::Rgb(r, g, b) => write!(out, ";{};2;{r};{g};{b}", base + 8),
                Color::Indexed(n) => write!(out, ";{};5;{n}", base + 8),
                named => write!(out, ";{}", base + named_code(named)),
            };
        }
        out + "m"
    }
}

fn named_code(color: Color) -> u32 {
    match color {
        Color::Black => 0,
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Gray => 7,
        Color::DarkGray => 60,
        Color::LightRed => 61,
        Color::LightGreen => 62,
        Color::LightYellow => 63,
        Color::LightBlue => 64,
        Color::LightMagenta => 65,
        Color::LightCyan => 66,
        _ => 67,
    }
}

impl<W: Write> Backend for Screen<W> {
    type Error = io::Error;

    fn draw<'a, I: Iterator<Item = (u16, u16, &'a Cell)>>(&mut self, content: I) -> io::Result<()> {
        self.frame.extend_from_slice(b"\x1b[?2026h");
        let mut at: Option<(u16, u16)> = None;
        let mut style: Option<Style> = None;
        let mut link: Option<Color> = None;
        for (x, y, cell) in content {
            if at != Some((x, y)) {
                queue!(self.frame, MoveTo(x, y))?;
            }
            let next = Style::new().fg(cell.fg).bg(cell.bg).add_modifier(cell.modifier);
            if style != Some(next) {
                let sgr = self.sgr(cell);
                self.frame.extend_from_slice(sgr.as_bytes());
                style = Some(next);
            }
            let to = Some(cell.underline_color).filter(|c| self.links && *c != Color::Reset);
            if link != to {
                let url = to.and_then(links::url_of).unwrap_or_default();
                write!(self.frame, "\x1b]8;;{url}\x1b\\")?;
                link = to;
            }
            // The last place before the terminal: nothing but the app moves its cursor or sets its modes.
            if cell.symbol().chars().any(char::is_control) {
                self.frame.push(b' ');
            } else {
                self.frame
                    .extend_from_slice(self.glyphs.show(cell.symbol()).as_bytes());
            }
            let wide = super::text::cells(cell.symbol()).max(1) as u16;
            at = Some((x + wide, y));
        }
        if link.is_some() {
            self.frame.extend_from_slice(b"\x1b]8;;\x1b\\");
        }
        self.frame.extend_from_slice(b"\x1b[0m");
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        queue!(self.frame, Hide)
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        queue!(self.frame, Show)
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(Position::ORIGIN)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let position = position.into();
        queue!(self.frame, MoveTo(position.x, position.y))
    }

    fn clear(&mut self) -> io::Result<()> {
        queue!(self.frame, Clear(ClearType::All))
    }

    fn clear_region(&mut self, _: ratatui::backend::ClearType) -> io::Result<()> {
        self.clear()
    }

    fn size(&self) -> io::Result<Size> {
        // Not always to be had: the common one rather than an app that ends.
        let (width, height) = terminal::size().unwrap_or((80, 24));
        Ok(Size { width, height })
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        Ok(WindowSize {
            columns_rows: self.size()?,
            pixels: Size::ZERO,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.frame.extend_from_slice(b"\x1b[?2026l");
        self.out.write_all(&self.frame)?;
        self.frame.clear();
        self.out.flush()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    #[test]
    fn cells_become_bytes() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 1));
        let link = links::style(Style::new(), "file:///a.md");
        buffer.set_string(0, 0, "giá", Style::new().fg(Color::Rgb(255, 0, 0)));
        buffer.set_string(4, 0, "a.md", link);
        let bytes = |depth, on| {
            let mut out = Vec::new();
            let mut screen = Screen::new(&mut out, depth, on);
            let cells: Vec<(u16, u16, &Cell)> = [0, 1, 2, 4, 5].map(|x| (x, 0, &buffer[(x, 0)])).to_vec();
            screen.draw(cells.into_iter()).unwrap();
            screen.flush().unwrap();
            String::from_utf8(out).unwrap()
        };
        let full = bytes(Depth::True, true);
        assert!(
            full.contains("\x1b[1;1H\x1b[0;38;2;255;0;0mgiá\x1b[1;5H"),
            "{full:?}"
        );
        assert!(
            full.contains("\x1b]8;;file:///a.md\x1b\\a.\x1b]8;;\x1b\\"),
            "{full:?}"
        );
        let hostile = links::style(Style::new(), "http://a.vn/\x1b\\\x1b]52;c;SEFDS0VE\x07z");
        assert_eq!(hostile, Style::new());
        assert!(full.starts_with("\x1b[?2026h") && full.ends_with("\x1b[?2026l"));
        let poor = bytes(Depth::Basic, false);
        assert!(
            poor.contains("\x1b[0;91mgiá") && !poor.contains("]8;"),
            "{poor:?}"
        );
    }
}
