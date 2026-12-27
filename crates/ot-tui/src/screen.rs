//! The loop: what the terminal and the agent say goes to the app, and the app onto the screen.

use crate::app::{Act, App, Ui};
use crate::prompt::burst::GAP;
use crate::ui::glyph::Glyphs;
use crate::ui::key::Key;
use crate::ui::term::{self, Screen};
use crate::ui::theme::Depth;
use crossterm::event::{Event, EventStream, KeyEventKind};
use futures::StreamExt;
use ot_core::runtime::Runtime;
use ot_core::update::{Channel, Install};
use ratatui::layout::Position;
use ratatui::terminal::Terminal;
use std::io::{self, BufWriter, Stdout};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, sleep_until, timeout, timeout_at};

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A session's id, or "latest".
    pub resume: Option<String>,
    /// ▸▸▸ may be switched on, after a warning.
    pub yolo: bool,
    /// How this copy came here, to say when there is a newer one.
    pub install: Option<Install>,
}

/// Between two frames.
const FRAME: Duration = Duration::from_millis(16);
/// What is unfinished when the user leaves gets this long.
const LEAVE: Duration = Duration::from_secs(2);

type Out = Terminal<Screen<BufWriter<Stdout>>>;

fn open() -> io::Result<Out> {
    term::enter()?;
    let env = |name: &str| std::env::var(name).ok();
    let screen = Screen::new(
        BufWriter::new(io::stdout()),
        Depth::of(env),
        crate::ui::links::supported(env),
    );
    let mut terminal = Terminal::new(screen)?;
    terminal.clear()?;
    Ok(terminal)
}

pub(crate) fn draw<W: io::Write>(terminal: &mut Terminal<Screen<W>>, app: &mut App) -> io::Result<()> {
    // Before the frame: a cleared screen has to be drawn again, whole.
    let setting = app.config.str("ui.glyphs");
    let glyphs = Glyphs::of(setting, |name| std::env::var(name).ok(), cfg!(windows));
    if terminal.backend().glyphs != glyphs {
        terminal.backend_mut().glyphs = glyphs;
        crate::ui::glyph::set(glyphs);
        terminal.clear()?;
    }
    terminal.draw(|frame| {
        let area = frame.area();
        if let Some((x, y)) = app.draw(area, frame.buffer_mut()) {
            frame.set_cursor_position(Position::new(x, y));
        }
    })?;
    if !app.raw.is_empty() {
        terminal.backend_mut().raw(&std::mem::take(&mut app.raw))?;
    }
    Ok(())
}

/// Asked to stop from outside: a closed window, a shutdown.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let of = |kind| signal(kind).ok();
        let (Some(mut end), Some(mut gone), Some(mut cut)) = (
            of(SignalKind::terminate()),
            of(SignalKind::hangup()),
            of(SignalKind::interrupt()),
        ) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = end.recv() => {}
            _ = gone.recv() => {}
            // Not a key: the terminal is in raw mode. From `kill -INT`, or an editor that left it cooked.
            _ = cut.recv() => {}
        }
    }
    #[cfg(windows)]
    {
        let (Ok(mut close), Ok(mut off)) = (
            tokio::signal::windows::ctrl_close(),
            tokio::signal::windows::ctrl_shutdown(),
        ) else {
            return std::future::pending().await;
        };
        tokio::select! {
            _ = close.recv() => {}
            _ = off.recv() => {}
        }
    }
}

fn key_of(event: &Event) -> Option<Key> {
    let Event::Key(key) = event else {
        return None;
    };
    (key.kind != KeyEventKind::Release).then(|| Key::read(key))
}

/// Keys that follow within a few milliseconds belong together; anything else that came is handled after them.
async fn hear(app: &mut App, first: Event, events: &mut EventStream) {
    let mut next = Some(first);
    while let Some(event) = next.take() {
        let Some(key) = key_of(&event) else {
            match event {
                Event::Paste(text) => app.paste(&text),
                Event::Mouse(mouse) => app.mouse(mouse),
                Event::FocusGained => app.attention.focus(true),
                Event::FocusLost => app.attention.focus(false),
                _ => {}
            }
            return;
        };
        let mut keys = vec![key];
        while let Ok(Some(Ok(event))) = timeout(Duration::from_millis(GAP), events.next()).await {
            match key_of(&event) {
                Some(key) => keys.push(key),
                None if matches!(event, Event::Key(_)) => {}
                None => {
                    next = Some(event);
                    break;
                }
            }
        }
        app.keys(&keys);
    }
}

/// Waits for the stopped answer to be saved, for the files and the servers. Returns what to print once the
/// terminal is back.
async fn finish(app: &mut App, acts: &mut UnboundedReceiver<Act>) -> Vec<String> {
    let deadline = Instant::now() + LEAVE;
    while app.is_busy() || app.agents.values().any(|a| a.status.is_active()) {
        match timeout_at(deadline, acts.recv()).await {
            Ok(Some(act)) => act(app),
            _ => break,
        }
    }
    let rt = app.rt.clone();
    let (lines, _) = tokio::join!(
        app.settle_all(),
        timeout_at(deadline.max(Instant::now() + LEAVE / 4), rt.mcp.stop())
    );
    // Windows keeps the store's file locked while it is open.
    rt.set_memory(false);
    lines
}

async fn go(app: &mut App, acts: &mut UnboundedReceiver<Act>, terminal: &mut Out) -> io::Result<()> {
    let mut events = EventStream::new();
    let stop = stopped();
    tokio::pin!(stop);
    loop {
        app.tick();
        let drawn = Instant::now();
        draw(terminal, app)?;
        if app.leaving {
            return Ok(());
        }
        if app.editing {
            app.editing = false;
            // Its reader would take the editor's keys.
            drop(events);
            term::leave();
            app.edit_outside().await;
            *terminal = open()?;
            events = EventStream::new();
            continue;
        }
        let wake = drawn + Duration::from_millis(app.next_change().max(1) as u64);
        tokio::select! {
            act = acts.recv() => {
                if let Some(act) = act {
                    act(app);
                }
            }
            event = events.next() => match event {
                Some(Ok(event)) => hear(app, event, &mut events).await,
                // The terminal is gone.
                Some(Err(_)) | None => app.quit(),
            },
            () = sleep_until(wake) => {}
            () = &mut stop => app.quit(),
        }
        // News comes in bursts: all of it into one frame, and no more frames than a screen can show.
        let next = drawn + FRAME;
        loop {
            while let Ok(act) = acts.try_recv() {
                act(app);
            }
            if app.leaving || Instant::now() >= next {
                break;
            }
            tokio::select! {
                act = acts.recv() => {
                    if let Some(act) = act {
                        act(app);
                    }
                }
                () = sleep_until(next) => {}
            }
        }
    }
}

/// Runs until the user leaves. What could not be saved is said on the way out.
pub async fn run(rt: Arc<Runtime>, options: Options) -> io::Result<()> {
    let (send, mut acts) = unbounded_channel();
    let mut app = App::new(rt, Ui(send));
    term::guard_panics();
    let mut terminal = open()?;
    app.start(options.resume, options.yolo);
    if let Some(install) = options.install {
        app.look_for_update(Channel::default(), install);
    }
    let result = go(&mut app, &mut acts, &mut terminal).await;
    app.quit();
    let lines = finish(&mut app, &mut acts).await;
    let _ = terminal.backend_mut().raw(&app.attention.end());
    term::leave();
    for line in lines {
        eprintln!("{line}");
    }
    result
}
