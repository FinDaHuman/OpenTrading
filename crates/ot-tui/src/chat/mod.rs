//! The conversation on screen: what each entry is, which part of it shows, scrolling, and the text a drag
//! marks.

mod agents;
mod desk;
mod rows;
pub mod steps;

pub use desk::{playbook_name, progress_of, run_id_of, run_summary, so_far, status_text};

use crate::ui::highlight::Highlighter;
use crate::ui::links::Links;
use crate::ui::text::{truncate, width};
use crate::ui::theme::{bold, fg};
use crate::ui::{Row, theme};
use indexmap::IndexMap;
use ot_core::desk::tool::DESK_RUN;
use ot_core::desk::{Playbook, RunView};
use ot_core::memory::cards::{CardDraft, CardKind, CardState};
use ot_core::mentions::AttachedFile;
use ot_core::subagents::View;
use ot_core::subagents::tools::SPAWN_SUBAGENT;
use ot_core::tools::chart::ChartData;
use ot_core::tools::loaded::loaded_prefix_of;
use ot_core::tools::outcome::SOURCE_FAILED_PREFIX;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallState {
    #[default]
    Running,
    Ok,
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub label: String,
    /// What the tool's server calls it, for people.
    pub title: Option<String>,
    /// Whether its server says that it only reads. Unknown while the server is away.
    pub reads: Option<bool>,
    pub state: CallState,
    pub output: String,
    pub millis: Option<u64>,
    /// Where its data came from, by its own word.
    pub source: Option<String>,
    /// "✓ Đã cho phép …", the user's answer to the approval card.
    pub decision: Option<String>,
    /// The model request that made it: subagents started together stand together.
    pub step: Option<u32>,
}

/// The source a data tool names in its result. `trusted`: only a data server's word counts, not that of a web page, a
/// file or another server.
pub fn source_of(output: &str, trusted: bool) -> Option<String> {
    let at = output.rfind("\"provenance\"").filter(|_| trusted)?;
    let named = ot_base::re!(r#""source"\s*:\s*"([^"\\]{2,24})""#).captures(&output[at..])?;
    Some(named[1].to_owned())
}

/// A message that waits for the answer before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub text: String,
    /// It is in the input box now.
    pub edited: bool,
}

#[derive(Clone, Debug)]
pub enum Item {
    User {
        text: String,
        files: Vec<AttachedFile>,
    },
    Answer {
        text: String,
        done: bool,
    },
    /// Times are missing on a session opened again: its file keeps none.
    Thought {
        text: String,
        done: bool,
        started: Option<i64>,
        millis: Option<i64>,
    },
    Tool(Call),
    /// Where the steps of a turn stand, right under its question.
    Steps,
    Info(String),
    Warning(String),
    Error(String),
    Chart(Box<ChartData>),
    Compacted {
        summary: Option<String>,
        sizes: Option<(f64, f64)>,
        pruned: usize,
    },
    /// A background agent or a desk run ended.
    Notice {
        text: String,
        good: Option<bool>,
    },
    Done {
        millis: i64,
        background: usize,
        unanswered: bool,
    },
    /// A suggestion to remember something.
    Card {
        id: String,
        card: Box<CardDraft>,
        state: CardState,
        saved: Option<(CardKind, i64)>,
    },
}

impl Item {
    fn call(&self) -> Option<&Call> {
        if let Self::Tool(call) = self {
            Some(call)
        } else {
            None
        }
    }
}

/// Config `ui.thinking`. Only the screen: the effort decides whether the model thinks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Thinking {
    Collapsed,
    #[default]
    Full,
    Hidden,
}

impl Thinking {
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("collapsed") => Self::Collapsed,
            Some("hidden") => Self::Hidden,
            _ => Self::Full,
        }
    }
}

/// Config `ui.toolCalls`: the steps of a turn once its answer is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// One line for all.
    #[default]
    Folded,
    /// One line each.
    List,
    /// Each with its result.
    Full,
}

impl Show {
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("list") => Self::List,
            Some("full") => Self::Full,
            _ => Self::Folded,
        }
    }
}

/// What the rows are drawn from beside the entries.
pub struct Look<'a> {
    pub now: i64,
    pub width: usize,
    /// Cells free at each side of the column.
    pub margin: usize,
    /// Ctrl+O.
    pub expand: bool,
    pub thinking: Thinking,
    pub steps: Show,
    /// The turn that runs now.
    pub live: Option<steps::Live>,
    /// Calls that wait for the user, and what for.
    pub waiting: HashMap<String, &'static str>,
    /// Subagents that wait for the user.
    pub asking: HashSet<String>,
    pub agents: &'a IndexMap<String, View>,
    pub runs: &'a IndexMap<String, RunView>,
    /// Subagents running, and how many may.
    pub slots: (usize, usize),
    pub playbooks: &'a [Arc<dyn Playbook>],
    /// What works is listed above the input box: here it takes no room.
    pub docked: bool,
    pub queue: Vec<Waiting>,
}

pub struct Entry {
    pub id: u64,
    pub item: Item,
    /// By a click; ctrl+o opens all.
    opened: bool,
    /// Its rows, for a width and Ctrl+O.
    cache: Option<Drawn>,
}

type Drawn = ((usize, usize, bool, bool), Rc<Vec<Row>>);

/// Where the view stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Top {
    /// At the end, following what comes.
    #[default]
    End,
    /// A row of an entry is the first one shown.
    At(u64, usize),
    /// Something opens or closes: this entry stays on this row of the screen.
    Hold(u64, usize),
    /// The same from the middle of an entry: a row of it, and how many there were. If they are still as many,
    /// it did not change.
    Keep(u64, usize, usize),
}

/// A letter of the conversation: the entry, its row, the cell.
type Place = (usize, usize, usize);

/// The entries of a turn that its steps stand for.
#[derive(Default)]
struct Fold {
    calls: Vec<usize>,
    thoughts: usize,
    open: bool,
    live: bool,
    millis: Option<i64>,
}

#[derive(Default)]
struct Layout {
    /// The first row of every entry; hidden ones take none.
    starts: Vec<usize>,
    total: usize,
    height: usize,
    top: usize,
    area: Rect,
    rows: Vec<Rc<Vec<Row>>>,
}

#[derive(Default)]
pub struct Chat {
    entries: Vec<Entry>,
    last_id: u64,
    top: Top,
    layout: Layout,
    /// Rows there were when the view left the end: more means something new.
    seen: usize,
    marked: Option<(Place, Place)>,
    pub links: Links,
    highlighter: RefCell<Highlighter>,
}

const OWN_ROW: [&str; 2] = [DESK_RUN, "ask_user"];
/// Words before a call that are shorter than this are said of the step, not of the answer.
const ASIDE: usize = 280;

impl Chat {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, item: Item) -> u64 {
        self.last_id += 1;
        self.entries.push(Entry {
            id: self.last_id,
            item,
            opened: false,
            cache: None,
        });
        self.last_id
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        (self.top, self.marked, self.seen) = Default::default();
        // Rows of what is gone: a key may come before the next frame.
        self.layout = Layout::default();
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.entries.iter().rev().find(|e| e.id == id).map(|e| &e.item)
    }

    pub fn edit(&mut self, id: u64, change: impl FnOnce(&mut Item)) {
        if let Some(entry) = self.entries.iter_mut().rev().find(|e| e.id == id) {
            change(&mut entry.item);
            entry.cache = None;
        }
    }

    pub fn edit_call(&mut self, id: &str, change: impl FnOnce(&mut Call)) -> bool {
        for entry in self.entries.iter_mut().rev() {
            if let Item::Tool(call) = &mut entry.item
                && call.id == id
            {
                change(call);
                entry.cache = None;
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    pub fn call(&self, id: &str) -> Option<&Call> {
        self.entries
            .iter()
            .rev()
            .filter_map(|e| e.item.call())
            .find(|c| c.id == id)
    }

    /// The question a call belongs to.
    pub fn turn_of(&self, call: &str) -> Option<u64> {
        let mut turn = None;
        for entry in &self.entries {
            match &entry.item {
                Item::User { .. } => turn = Some(entry.id),
                Item::Tool(c) if c.id == call => return turn,
                _ => {}
            }
        }
        None
    }

    /// Every call still marked running ended without a result.
    pub fn stop_calls(&mut self) {
        for entry in &mut self.entries {
            if let Item::Tool(call) = &mut entry.item
                && call.state == CallState::Running
            {
                (call.state, call.output) = (CallState::Failed, "Đã dừng.".into());
                entry.cache = None;
            }
        }
    }

    pub fn retain(&mut self, keep: impl Fn(u64, &Item) -> bool) {
        let before = self.entries.len();
        self.entries.retain(|e| keep(e.id, &e.item));
        if self.entries.len() != before {
            // Its rows no longer match the entries; the next frame makes new ones.
            self.layout = Layout::default();
        }
        self.marked = None;
    }

    fn is_shown(item: &Item, thinking: Thinking) -> bool {
        match item {
            Item::Answer { text, done } => !done || !text.trim().is_empty(),
            Item::Thought { .. } if thinking == Thinking::Hidden => false,
            // A block without words (some providers keep them) is worth a line only once it took a while.
            Item::Thought {
                text, done, millis, ..
            } => !rows::thought(text).is_empty() || (*done && millis.unwrap_or(0) >= 1000),
            _ => true,
        }
    }

    /// Calls their turn's steps stand for. One that failed, that the user let run or that waits for them keeps
    /// its row.
    fn folds(item: &Item, look: &Look) -> bool {
        let Some(call) = item.call().filter(|c| !OWN_ROW.contains(&c.name.as_str())) else {
            return false;
        };
        let asks = |v: &View| v.parent_call.as_deref() == Some(&call.id) && look.asking.contains(&v.id);
        match call.state {
            CallState::Running => !look.waiting.contains_key(&call.id) && !look.agents.values().any(asks),
            CallState::Failed => loaded_prefix_of(&call.output).is_some(),
            CallState::Ok => {
                !steps::changes(call)
                    && call.decision.is_none()
                    && !call.output.starts_with(SOURCE_FAILED_PREFIX)
            }
        }
    }

    /// Which entries show, and what each turn's steps stand for.
    fn arrange(&self, look: &Look) -> (Vec<bool>, HashMap<usize, Fold>) {
        let mut shown: Vec<bool> = self
            .entries
            .iter()
            .map(|e| Self::is_shown(&e.item, look.thinking))
            .collect();
        let mut folds = HashMap::new();
        let heads: Vec<usize> = (0..self.entries.len())
            .filter(|i| matches!(self.entries[*i].item, Item::Steps))
            .collect();
        for (n, &at) in heads.iter().enumerate() {
            let end = heads.get(n + 1).copied().unwrap_or(self.entries.len());
            let mut fold = Fold {
                live: look.live.is_some() && n + 1 == heads.len(),
                open: self.entries[at].opened,
                ..Fold::default()
            };
            // With every step spelled out there is nothing to stand for: only the head of the one that runs.
            let spelled = look.expand || (look.steps == Show::Full && !fold.live);
            let last = (at + 1..end)
                .rev()
                .find(|i| self.entries[*i].item.call().is_some());
            for i in at + 1..end {
                match &self.entries[i].item {
                    Item::Done {
                        millis, unanswered, ..
                    } => {
                        fold.millis = Some(*millis);
                        // What still runs behind is listed above the input box.
                        shown[i] = *unanswered || spelled;
                    }
                    _ if spelled => {}
                    item if Self::folds(item, look) => {
                        fold.calls.push(i);
                        shown[i] = fold.open && !fold.live;
                    }
                    Item::Thought { .. } if shown[i] && look.thinking == Thinking::Collapsed => {
                        fold.thoughts += 1;
                        shown[i] = fold.open && !fold.live;
                    }
                    Item::Answer { text, done: true }
                        if last.is_some_and(|l| l > i) && text.len() < ASIDE =>
                    {
                        shown[i] = fold.open && !fold.live;
                    }
                    _ => {}
                }
            }
            folds.insert(at, fold);
        }
        (shown, folds)
    }

    /// The spawn calls of one model request, which show as one block.
    fn siblings(&self, at: usize) -> std::ops::Range<usize> {
        let step = |i: usize| {
            let call = self
                .entries
                .get(i)?
                .item
                .call()
                .filter(|c| c.name == SPAWN_SUBAGENT)?;
            call.step
        };
        let (mut from, mut to) = (at, at + 1);
        if let Some(own) = step(at) {
            while from > 0 && step(from - 1) == Some(own) {
                from -= 1;
            }
            while step(to) == Some(own) {
                to += 1;
            }
        }
        from..to
    }

    fn rows_of(&mut self, i: usize, look: &Look, fold: Option<&Fold>) -> Rc<Vec<Row>> {
        if let Some(fold) = fold {
            let calls = fold
                .calls
                .iter()
                .filter_map(|c| self.entries[*c].item.call())
                .collect();
            let steps = steps::Steps {
                calls,
                thoughts: fold.thoughts,
                open: fold.open,
                millis: fold.millis,
            };
            let list = look.steps == Show::List && !fold.open;
            return Rc::new(match (fold.live, list) {
                (true, _) => steps.live(look),
                (false, true) => steps.list(look),
                (false, false) => steps.folded(look.width),
            });
        }
        let entry = &self.entries[i];
        // Only what looks different once the talk went on.
        let past = matches!(entry.item, Item::Chart(_))
            && self.entries[i..]
                .iter()
                .any(|e| matches!(e.item, Item::User { .. }));
        let full = look.steps == Show::Full && matches!(entry.item, Item::Tool(_));
        let open = look.expand || full || entry.opened;
        let still = match &entry.item {
            Item::Tool(call) => {
                call.state != CallState::Running && call.name != SPAWN_SUBAGENT && call.name != DESK_RUN
            }
            Item::Thought { done, .. } | Item::Answer { done, .. } => *done,
            _ => true,
        };
        let key = (
            look.width,
            look.margin,
            open || (matches!(entry.item, Item::Thought { .. }) && look.thinking == Thinking::Full),
            past,
        );
        if let Some((_, rows)) = entry.cache.as_ref().filter(|c| still && c.0 == key) {
            return rows.clone();
        }
        let mut painter = rows::Painter {
            look,
            open,
            past,
            links: &mut self.links,
            highlighter: &mut self.highlighter.borrow_mut(),
        };
        let rows = match &entry.item {
            Item::Tool(call) if call.name == SPAWN_SUBAGENT => {
                let range = {
                    // Borrowed apart from the painter's links.
                    let entries = &self.entries;
                    let step = |i: usize| {
                        entries
                            .get(i)?
                            .item
                            .call()
                            .filter(|c| c.name == SPAWN_SUBAGENT)?
                            .step
                    };
                    let own = step(i);
                    let from = (0..i)
                        .rev()
                        .take_while(|n| own.is_some() && step(*n) == own)
                        .last()
                        .unwrap_or(i);
                    let to = (i + 1..)
                        .take_while(|n| own.is_some() && step(*n) == own)
                        .last()
                        .unwrap_or(i);
                    from..to + 1
                };
                let calls: Vec<&Call> = self.entries[range.clone()]
                    .iter()
                    .filter_map(|e| e.item.call())
                    .collect();
                let open = look.expand || self.entries[range.start].opened;
                agents::rows(&calls, i - range.start, open, look)
            }
            item => painter.rows(item),
        };
        let rows = Rc::new(rows);
        if still {
            self.entries[i].cache = Some((key, rows.clone()));
        }
        rows
    }

    /// A blank row above, except between calls that follow each other.
    fn has_gap(&self, before: Option<usize>, i: usize) -> bool {
        let Some(before) = before else {
            return false;
        };
        let is_call = |n: usize| {
            self.entries[n]
                .item
                .call()
                .filter(|c| c.name != SPAWN_SUBAGENT)
                .is_some()
        };
        if self.entries[i]
            .item
            .call()
            .is_some_and(|c| c.name == SPAWN_SUBAGENT)
        {
            return self.siblings(i).start == i;
        }
        !(is_call(before) && is_call(i))
    }

    fn lay_out(&mut self, look: &Look, area: Rect) {
        let (shown, folds) = self.arrange(look);
        let mut layout = Layout {
            height: usize::from(area.height),
            area,
            ..Layout::default()
        };
        let mut before = None;
        for (i, shown) in shown.into_iter().enumerate() {
            layout.starts.push(layout.total);
            let mut rows = Rc::default();
            if shown {
                rows = self.rows_of(i, look, folds.get(&i));
                if !rows.is_empty() {
                    if self.has_gap(before, i) {
                        rows = Rc::new([&[Row::default()], rows.as_slice()].concat());
                    }
                    before = Some(i);
                }
            }
            layout.total += rows.len();
            layout.rows.push(rows);
        }
        if !look.queue.is_empty() {
            // Not sent yet, so no entry: they stand after the last one.
            layout.starts.push(layout.total);
            let rows = Rc::new(waiting(&look.queue, look.width));
            layout.total += rows.len();
            layout.rows.push(rows);
        }
        let end = layout.total.saturating_sub(layout.height);
        let index = |id: u64| self.entries.binary_search_by_key(&id, |e| e.id).ok();
        let now = match self.top {
            Top::Keep(id, row, rows) if index(id).is_some_and(|i| layout.rows[i].len() == rows) => {
                Top::At(id, row)
            }
            Top::Keep(id, ..) => Top::Hold(id, 0),
            other => other,
        };
        let top = match now {
            Top::Keep(..) | Top::End => end,
            Top::At(id, row) => index(id).map_or(end, |i| {
                layout.starts[i] + row.min(layout.rows[i].len().saturating_sub(1))
            }),
            Top::Hold(id, y) => index(id).map_or(end, |i| {
                // Folded into a group, its place goes to the row above.
                let has = |n: &usize| !layout.rows[*n].is_empty();
                let i = (0..=i)
                    .rev()
                    .find(has)
                    .or_else(|| (i..self.entries.len()).find(has))
                    .unwrap_or(i);
                self.seen = layout.total;
                (layout.starts[i] + usize::from(is_blank(layout.rows[i].first()))).saturating_sub(y)
            }),
        };
        layout.top = top.min(end);
        self.top = if top >= end {
            Top::End
        } else {
            place_of(&layout, top)
                .and_then(|(i, row)| Some(Top::At(self.entries.get(i)?.id, row)))
                .unwrap_or(Top::End)
        };
        if self.top == Top::End {
            self.seen = layout.total;
        }
        self.layout = layout;
    }

    pub fn draw(&mut self, look: &Look, area: Rect, buffer: &mut Buffer) {
        self.lay_out(look, area);
        let marked = self.marked.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        for y in 0..area.height {
            let Some((i, r)) = place_of(&self.layout, self.layout.top + usize::from(y)) else {
                break;
            };
            let row = &self.layout.rows[i][r];
            if let Some(ground) = row.ground {
                // Two cells past the text at both sides: the margins of the column.
                let left = area.x.saturating_sub(2).max(buffer.area.x);
                let right = (area.right() + 2).min(buffer.area.right());
                for x in left..right {
                    buffer[(x, area.y + y)].set_bg(ground);
                }
            }
            let left = area.x.saturating_sub(row.shift as u16);
            if row.shift > 0 {
                // Over the lines beside the column.
                for x in left..(left + row.line.width() as u16).min(buffer.area.right()) {
                    buffer[(x, area.y + y)].reset();
                    buffer[(x, area.y + y)].set_bg(theme::BG);
                }
            }
            let room = area.width + 2 * row.shift as u16;
            buffer.set_line(left, area.y + y, &row.line, room.min(buffer.area.right() - left));
            let Some((from, to)) = marked.filter(|(a, b)| (a.0, a.1) <= (i, r) && (i, r) <= (b.0, b.1))
            else {
                continue;
            };
            let start = if (from.0, from.1) == (i, r) { from.2 } else { 0 }.max(row.gutter);
            let end = if (to.0, to.1) == (i, r) {
                to.2 + 1
            } else {
                usize::MAX
            }
            .min(row.line.width());
            for x in start..end.min(usize::from(room)) {
                if left + x as u16 >= buffer.area.right() {
                    break;
                }
                buffer[(left + x as u16, area.y + y)].set_style(Style::new().bg(theme::mix(
                    theme::BG,
                    theme::ACCENT,
                    0.4,
                )));
            }
        }
        self.pin(area, buffer);
    }

    /// The question whose answer fills the top of the view, when it is out of sight itself.
    fn asked(&self) -> Option<usize> {
        let (at, _) = place_of(&self.layout, self.layout.top)?;
        let is_user = |i: &usize| matches!(self.entries.get(*i).map(|e| &e.item), Some(Item::User { .. }));
        let own = (0..=at).rev().find(is_user)?;
        (self.layout.starts[own] + self.layout.rows[own].len() <= self.layout.top + 2).then_some(own)
    }

    fn pin(&self, area: Rect, buffer: &mut Buffer) {
        if area.height < 8 {
            return;
        }
        let Some(Item::User { text, .. }) = self.asked().map(|i| &self.entries[i].item) else {
            return;
        };
        // A new question just under it needs no reminder of the one before.
        let next = (2..5).find_map(|y| place_of(&self.layout, self.layout.top + y));
        if next.is_some_and(|(i, _)| {
            self.entries
                .get(i)
                .is_some_and(|e| matches!(e.item, Item::User { .. }))
        }) {
            return;
        }
        let cells = usize::from(area.width);
        let hint = "ctrl+↑ lên";
        let said = truncate(
            text.lines().next().unwrap_or_default(),
            cells.saturating_sub(width(hint) + 5),
        );
        let left = vec![
            Span::styled("› ", bold(theme::ACCENT)),
            Span::styled(said, fg(theme::TX2)),
        ];
        let rows = [
            steps::ends(left, hint.into(), cells).line,
            Line::styled("─".repeat(cells), fg(theme::RULE)),
        ];
        for (y, line) in (area.y..).zip(rows) {
            let under = place_of(&self.layout, self.layout.top + usize::from(y - area.y));
            let shift = under.map_or(0, |(i, r)| self.layout.rows[i][r].shift) as u16;
            for x in area.x.saturating_sub(shift)..(area.right() + shift).min(buffer.area.right()) {
                buffer[(x, y)].reset();
                buffer[(x, y)].set_bg(theme::BG);
            }
            buffer.set_line(area.x, y, &line, area.width);
        }
    }

    /// Another question came after the last ultradesk was started.
    pub fn left_desk(&self) -> bool {
        let is_desk = |e: &Entry| e.item.call().is_some_and(|c| c.name == DESK_RUN);
        let at = self.entries.iter().rposition(is_desk);
        at.is_some_and(|at| {
            self.entries[at..]
                .iter()
                .any(|e| matches!(e.item, Item::User { .. }))
        })
    }

    /// Up to the question above, down to the one below.
    pub fn next_question(&mut self, down: bool) {
        let top = self.layout.top;
        let is_user = |i: &usize| matches!(self.entries.get(*i).map(|e| &e.item), Some(Item::User { .. }));
        let mut all = (0..self.entries.len().min(self.layout.starts.len())).filter(is_user);
        let start = |i: usize| self.layout.starts[i] + usize::from(is_blank(self.layout.rows[i].first()));
        let to = if down {
            all.find(|i| start(*i) > top)
        } else {
            all.rfind(|i| start(*i) < top)
        };
        match to {
            Some(i) => self.scroll(start(i) as isize - top as isize),
            None if down => self.go_to_end(),
            None => self.go_to_start(),
        }
    }

    /// Scrolled up; true inside when there is something new below.
    pub fn away(&self) -> Option<bool> {
        (self.top != Top::End).then_some(self.layout.total > self.seen)
    }

    /// The entry a row of the last frame belongs to, unless it is gone since; the row in it, and its rows.
    fn place(&self, row: usize) -> Option<(u64, usize, usize)> {
        let (i, row) = place_of(&self.layout, row)?;
        Some((self.entries.get(i)?.id, row, self.layout.rows[i].len()))
    }

    pub fn scroll(&mut self, rows: isize) {
        let end = self.layout.total.saturating_sub(self.layout.height);
        let top = self.layout.top.saturating_add_signed(rows).min(end);
        self.top = if top >= end {
            Top::End
        } else {
            self.place(top)
                .map_or(Top::End, |(entry, row, _)| Top::At(entry, row))
        };
        // The next notch starts from here even when no frame came between.
        self.layout.top = top;
    }

    /// Half a screen.
    pub fn page(&mut self, down: bool) {
        let half = (self.layout.height / 2).max(1) as isize;
        self.scroll(if down { half } else { -half });
    }

    pub fn go_to_start(&mut self) {
        self.scroll(isize::MIN / 2);
    }

    pub fn go_to_end(&mut self) {
        self.top = Top::End;
    }

    /// Before rows open or close everywhere: what stands at the top stays there.
    pub fn keep_place(&mut self) {
        if let Some((id, row, rows)) = self.place(self.layout.top) {
            self.top = if row == 0 {
                Top::Hold(id, 1)
            } else {
                Top::Keep(id, row, rows)
            };
        }
    }

    fn at(&self, x: u16, y: u16) -> Option<Place> {
        let area = self.layout.area;
        let y = usize::from(y.checked_sub(area.y)?);
        let (i, row) = place_of(&self.layout, self.layout.top + y)?;
        let left = area.x.saturating_sub(self.layout.rows[i][row].shift as u16);
        Some((i, row, usize::from(x.saturating_sub(left))))
    }

    /// A click opens or closes what it hits: a call, a group, reasoning, a block of agents.
    pub fn click(&mut self, x: u16, y: u16, look: &Look) {
        let Some((i, row, _)) = self.at(x, y).filter(|_| !look.expand) else {
            return;
        };
        let blank = usize::from(is_blank(self.layout.rows[i].first()));
        let head = self.layout.starts[i] + blank;
        let y = usize::from(y - self.layout.area.y);
        let screen_y = head.saturating_sub(self.layout.top).min(y);
        let Some(id) = self.entries.get(i).map(|e| e.id) else {
            return;
        };
        let target = match &self.entries[i].item {
            Item::Tool(call) if call.name == SPAWN_SUBAGENT => self.siblings(i).start,
            Item::Tool(_) | Item::Steps | Item::Chart(_) => i,
            Item::Thought { .. } if look.thinking == Thinking::Collapsed && row <= blank => i,
            _ => return,
        };
        self.entries[target].opened = !self.entries[target].opened;
        self.top = Top::Hold(id, screen_y);
    }

    pub fn mark_from(&mut self, x: u16, y: u16) {
        self.marked = self.at(x, y).map(|p| (p, p));
    }

    /// A drag past the edge scrolls.
    pub fn mark_to(&mut self, x: u16, y: u16) {
        let area = self.layout.area;
        // A panel can have taken all of its rows while the button is down.
        if area.height == 0 {
            return;
        }
        if y < area.y {
            self.scroll(-1);
        } else if y >= area.bottom() {
            self.scroll(1);
        }
        let y = y.clamp(area.y, area.bottom().saturating_sub(1));
        if let (Some((from, _)), Some(to)) = (self.marked, self.at(x, y)) {
            self.marked = Some((from, to));
        }
    }

    pub fn unmark(&mut self) -> bool {
        self.marked.take().is_some_and(|(a, b)| a != b)
    }

    /// The marked text: without decoration, wrapped rows joined again.
    pub fn marked(&self) -> Option<String> {
        let (a, b) = self.marked.filter(|(a, b)| a != b)?;
        let (from, to) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for i in from.0..=to.0 {
            let rows = self.layout.rows.get(i)?;
            for (r, row) in rows.iter().enumerate() {
                if (i, r) < (from.0, from.1) || (i, r) > (to.0, to.1) {
                    continue;
                }
                let first = (i, r) == (from.0, from.1);
                if !first {
                    match row.joins {
                        Some(joins) => {
                            out.truncate(out.trim_end_matches(' ').len());
                            out += joins;
                        }
                        None => out.push('\n'),
                    }
                }
                let start = if first { from.2 } else { 0 }.max(row.gutter);
                let end = if (i, r) == (to.0, to.1) {
                    to.2 + 1
                } else {
                    usize::MAX
                };
                out += &slice(&row.line, start, end);
            }
        }
        Some(crate::clipboard::clean(&out)).filter(|t| !t.trim().is_empty())
    }
}

/// The words of someone who asks, for a conversation drawn elsewhere.
pub fn bubble(text: &str, cells: usize) -> Vec<Row> {
    rows::bubble(
        &[Span::styled(text.trim().to_owned(), fg(theme::TX))],
        None,
        theme::RAISED,
        cells,
    )
}

/// Messages that are not sent yet, as the bubbles they will be.
fn waiting(queue: &[Waiting], cells: usize) -> Vec<Row> {
    let mut rows = vec![Row::default()];
    for one in queue {
        let (note, color) = if one.edited {
            ("đang sửa bên dưới", theme::ACCENT)
        } else {
            ("chờ gửi · ↑ để sửa", theme::TX3)
        };
        let text = truncate(one.text.lines().next().unwrap_or_default(), cells * 3 / 5);
        let words = [Span::styled(
            text,
            fg(if one.edited { theme::TX3 } else { theme::TX2 }),
        )];
        rows.extend(rows::bubble(&words, Some((note, color)), theme::PANEL, cells));
    }
    rows
}

fn is_blank(row: Option<&Row>) -> bool {
    row.is_some_and(|r| r.line.spans.is_empty() && r.ground.is_none())
}

fn place_of(layout: &Layout, row: usize) -> Option<(usize, usize)> {
    if row >= layout.total {
        return None;
    }
    // The last of those that start here has rows; hidden ones before it have none.
    let i = layout.starts.partition_point(|s| *s <= row).checked_sub(1)?;
    Some((i, row - layout.starts[i]))
}

/// The letters between two cells.
fn slice(line: &Line, from: usize, to: usize) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for letter in line.spans.iter().flat_map(|s| s.content.graphemes(true)) {
        if at >= from && at < to {
            out += letter;
        }
        at += width(letter);
    }
    out
}
