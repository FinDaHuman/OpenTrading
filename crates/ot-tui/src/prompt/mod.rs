//! The box the user writes in: its text with pastes, pictures and files as pills, what they asked before, and
//! drafts put aside.

pub mod burst;
pub mod history;
pub mod image;

use crate::ui::editor::{Editor, pill, pill_id};
use crate::ui::theme::{self, bold};
use history::{History, Pastes};
use ot_base::js;
use ot_core::mentions::mention_text;
use ot_core::tools::def::Image;
use ratatui::style::Style;
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Picture(Image),
    /// Chosen from the `@` list: the mention itself.
    File(String),
}

impl Part {
    fn label(&self, id: u32) -> String {
        match self {
            Self::Text(text) => paste_label(id, text),
            Self::Picture(_) => format!("[Image #{id}]"),
            Self::File(mention) => mention.clone(),
        }
    }

    fn style(&self) -> Style {
        if matches!(self, Self::File(_)) {
            bold(theme::ACCENT)
        } else {
            bold(theme::BG).bg(theme::THAM)
        }
    }
}

fn paste_label(id: u32, text: &str) -> String {
    match text.matches('\n').count() {
        0 => format!("[Pasted text #{id}]"),
        n => format!("[Pasted text #{id} +{n} lines]"),
    }
}

pub fn is_large(text: &str) -> bool {
    js::len(text) > 800 || text.matches('\n').count() > 2
}

/// Pasted text as the box keeps it.
pub fn normalize(text: &str) -> String {
    let text =
        ot_base::re!(r"\x1b(\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)|[@-_])").replace_all(text, "");
    let text = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    text.chars()
        .filter(|c| (!c.is_control() || *c == '\n') && pill_id(*c).is_none())
        .collect()
}

/// What a box held: a draft put aside, a message waiting its turn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// With pills as their characters.
    text: String,
    parts: BTreeMap<u32, Part>,
}

impl Draft {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.into(),
            parts: BTreeMap::new(),
        }
    }

    fn expand(&self, of: impl Fn(u32, &Part) -> String) -> String {
        let mut out = String::new();
        for c in self.text.chars() {
            match pill_id(c).and_then(|id| Some((id, self.parts.get(&id)?))) {
                Some((id, part)) => out += &of(id, part),
                None => out.push(c),
            }
        }
        out
    }

    /// As the box shows it.
    pub fn shown(&self) -> String {
        self.expand(|id, part| part.label(id))
    }

    /// As the model gets it. A picture keeps its label beside it.
    pub fn sent(&self) -> String {
        self.expand(|id, part| {
            if let Part::Text(text) = part {
                text.clone()
            } else {
                part.label(id)
            }
        })
    }

    pub fn pictures(&self) -> Vec<Image> {
        let of = |c| {
            if let Part::Picture(image) = self.parts.get(&pill_id(c)?)? {
                Some(image.clone())
            } else {
                None
            }
        };
        self.text.chars().filter_map(of).collect()
    }

    fn pastes(&self) -> Pastes {
        let of = |c| {
            let id = pill_id(c)?;
            if let Part::Text(text) = self.parts.get(&id)? {
                Some((id.to_string(), text.clone()))
            } else {
                None
            }
        };
        self.text.chars().filter_map(of).collect()
    }

    /// The same draft after its full text was edited elsewhere: pastes still there are pills again.
    pub fn edited(&self, text: &str) -> Self {
        let mut text = text.to_owned();
        for (id, part) in &self.parts {
            let whole = if let Part::Text(text) = part {
                text.clone()
            } else {
                part.label(*id)
            };
            if let Some(at) = text.find(&whole) {
                text.replace_range(at..at + whole.len(), &pill(*id).to_string());
            }
        }
        let parts = self
            .parts
            .iter()
            .filter(|(id, _)| text.contains(pill(**id)))
            .map(|(id, p)| (*id, p.clone()))
            .collect();
        Self { text, parts }
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Several as one, a line each.
    pub fn join(drafts: impl IntoIterator<Item = Self>) -> Self {
        let mut out = Self::default();
        for draft in drafts.into_iter().filter(|d| !d.is_blank()) {
            if !out.text.is_empty() {
                out.text.push('\n');
            }
            out.text += &draft.text;
            out.parts.extend(draft.parts);
        }
        out
    }
}

/// Ctrl+R.
#[derive(Debug)]
pub struct Search {
    pub query: String,
    skip: usize,
    before: Draft,
}

#[derive(Debug, Default)]
pub struct Prompt {
    pub editor: Editor,
    parts: BTreeMap<u32, Part>,
    last_id: u32,
    pub history: History,
    /// What ↑ last put in the box, and the entry it came from: its labels have numbers of their own.
    shown: Option<(Draft, String)>,
    aside: Option<Draft>,
    pub search: Option<Search>,
    /// The text whose list Esc closed.
    dismissed: Option<String>,
    /// The row of the open list.
    pub picked: usize,
}

impl Prompt {
    pub fn new(history: History) -> Self {
        Self {
            history,
            ..Self::default()
        }
    }

    pub fn draft(&self) -> Draft {
        let text = self.editor.text().to_owned();
        let used = |id: &u32| text.contains(pill(*id));
        let parts = self
            .parts
            .iter()
            .filter(|(id, _)| used(id))
            .map(|(id, p)| (*id, p.clone()))
            .collect();
        Draft { text, parts }
    }

    pub fn is_empty(&self) -> bool {
        self.editor.is_empty()
    }

    pub fn set(&mut self, draft: &Draft) {
        for (id, part) in &draft.parts {
            self.editor.label(*id, &part.label(*id), part.style());
            self.parts.insert(*id, part.clone());
            self.last_id = self.last_id.max(*id);
        }
        self.editor.set(&draft.text);
        self.picked = 0;
        self.dismissed = None;
    }

    pub fn clear(&mut self) {
        self.set(&Draft::default());
    }

    /// Puts a pill at the cursor.
    pub fn insert(&mut self, part: Part) {
        self.last_id += 1;
        let id = self.last_id;
        self.editor.label(id, &part.label(id), part.style());
        self.parts.insert(id, part);
        self.editor.insert(&format!("{} ", pill(id)));
        self.changed();
    }

    pub fn paste(&mut self, text: &str) {
        let text = normalize(text);
        if is_large(&text) {
            self.insert(Part::Text(text));
        } else {
            self.editor.insert(&text);
            self.changed();
        }
    }

    /// The text changed: the list starts at its top, and one Esc closed may open again.
    pub fn changed(&mut self) {
        self.picked = 0;
        if self.dismissed.as_deref() != Some(self.editor.text()) {
            self.dismissed = None;
        }
    }

    pub fn dismiss(&mut self) {
        self.dismissed = Some(self.editor.text().to_owned());
    }

    fn is_dismissed(&self) -> bool {
        self.dismissed.as_deref() == Some(self.editor.text())
    }

    /// A command being typed, without its slash.
    pub fn command(&self) -> Option<&str> {
        let name = self.editor.text().strip_prefix('/')?;
        (!name.contains(char::is_whitespace) && !self.is_dismissed()).then_some(name)
    }

    /// The `@word` before the cursor: where it stands and what it asks for.
    pub fn mention(&self) -> Option<(Range<usize>, &str)> {
        let text = self.editor.text();
        if text.starts_with('/') || self.is_dismissed() {
            return None;
        }
        let before = &text[..self.editor.cursor()];
        let found = ot_base::re!("(?:^|\\s)(@\"?([^\\s\"]*))$").captures(before)?;
        Some((found.get(1)?.range(), found.get(2)?.as_str()))
    }

    /// The path in place of the `@word`. `open`: a folder's list goes on inside it.
    pub fn mention_with(&mut self, path: &str, open: bool) {
        let Some((range, _)) = self.mention() else {
            return;
        };
        self.editor.delete(range);
        if open && path.ends_with('/') {
            self.editor.insert(&format!("@{path}"));
            self.changed();
        } else {
            self.insert(Part::File(mention_text(path)));
        }
    }

    /// What a copy of a part of the box holds: a paste, not its label.
    pub fn copied(&self) -> Option<String> {
        let text = self.editor.text()[self.editor.selection()?].to_owned();
        let draft = Draft {
            text,
            parts: self.parts.clone(),
        };
        Some(draft.sent())
    }

    /// Remembers the text for ↑. `only`: a command whose arguments must not be written to disk.
    pub fn remember(&mut self, only: Option<&str>, now: i64) {
        let draft = self.draft();
        match only {
            Some(name) => self.history.add(&format!("/{name}"), Pastes::new(), now),
            None => self.history.add(&draft.shown(), draft.pastes(), now),
        }
    }

    /// Text from the history, its pastes as pills again.
    fn recalled(&mut self, text: &str) -> Draft {
        let pastes = self.history.pastes(text);
        let label = ot_base::re!(r"\[Pasted text #([0-9]+)(?: \+[0-9]+ lines)?\]");
        let mut draft = Draft::default();
        let mut from = 0;
        for found in label.captures_iter(text) {
            let (Some(whole), Some(content)) = (found.get(0), pastes.get(&found[1])) else {
                continue;
            };
            draft.text += &text[from..whole.start()];
            from = whole.end();
            self.last_id += 1;
            draft.text.push(pill(self.last_id));
            draft.parts.insert(self.last_id, Part::Text(content.clone()));
        }
        draft.text += &text[from..];
        draft
    }

    fn show(&mut self, text: &str, at_end: bool) {
        let draft = self.recalled(text);
        self.set(&draft);
        self.shown = Some((draft, text.to_owned()));
        if !at_end {
            self.editor.move_to(0);
        }
        // A recalled "/model" must not open its list, or the next ↑ would move in that.
        self.dismiss();
    }

    /// ↑ and ↓ past the text's first and last row. False when there is nothing more that way.
    pub fn recall(&mut self, down: bool) -> bool {
        let draft = self.draft();
        let same = self.shown.as_ref().filter(|s| s.0 == draft);
        let now = same.map_or_else(|| draft.shown(), |s| s.1.clone());
        let found = if down {
            self.history.newer(&now)
        } else {
            self.history.older(&now)
        };
        let Some(text) = found else {
            return false;
        };
        self.show(&text, down);
        true
    }

    /// Ctrl+S: puts the draft aside, or brings it back. Says which.
    pub fn toggle_aside(&mut self) -> bool {
        if self.draft().is_blank() {
            self.bring_back();
            return false;
        }
        self.aside = Some(self.draft());
        self.clear();
        true
    }

    /// After something was sent the draft put aside returns.
    pub fn bring_back(&mut self) {
        if self.is_empty()
            && let Some(draft) = self.aside.take()
        {
            self.set(&draft);
        }
    }

    pub fn start_search(&mut self) {
        self.search = Some(Search {
            query: String::new(),
            skip: 0,
            before: self.draft(),
        });
        self.search_with(String::new(), 0);
    }

    pub fn found(&self) -> usize {
        self.search
            .as_ref()
            .map_or(0, |s| self.history.search(&s.query).len())
    }

    fn search_with(&mut self, query: String, skip: usize) {
        let found = self.history.search(&query);
        if let Some(search) = &mut self.search {
            (search.query, search.skip) = (query, skip);
        }
        if let Some(text) = found.get(skip) {
            self.show(&text.clone(), true);
        }
    }

    pub fn search_older(&mut self) {
        if let Some((query, skip)) = self.search.as_ref().map(|s| (s.query.clone(), s.skip + 1))
            && skip < self.found()
        {
            self.search_with(query, skip);
        }
    }

    pub fn search_type(&mut self, c: char) {
        if let Some(search) = &self.search {
            self.search_with(format!("{}{c}", search.query), 0);
        }
    }

    /// Backspace; on an empty search it ends.
    pub fn search_back(&mut self) {
        let Some(mut query) = self.search.as_ref().map(|s| s.query.clone()) else {
            return;
        };
        if query.pop().is_none() {
            self.end_search(false);
        } else {
            self.search_with(query, 0);
        }
    }

    pub fn end_search(&mut self, keep: bool) {
        if let Some(search) = self.search.take().filter(|_| !keep) {
            self.set(&search.before);
        }
        self.history.reset();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ui::key::Key;

    fn prompt() -> (Prompt, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (Prompt::new(History::open(dir.path().join("h.jsonl"))), dir)
    }

    fn picture() -> Part {
        Part::Picture(Image {
            data: "AAAA".into(),
            media_type: "image/png".into(),
        })
    }

    #[test]
    fn as_before() {
        ot_golden::check_plain("tui/prompt/parts", "isLargePaste", |a| {
            is_large(a[0].as_str().unwrap()).into()
        });
        ot_golden::check_plain("tui/prompt/parts", "pasteLabel", |a| {
            paste_label(a[0].as_u64().unwrap() as u32, a[1].as_str().unwrap()).into()
        });
        assert_eq!(normalize("a\r\nb\rc\td\x1b[31m\u{100001}"), "a\nb\nc    d");
    }

    #[test]
    fn pills_hold_what_was_pasted() {
        let (mut p, _dir) = prompt();
        p.editor.insert("so ");
        p.paste("1\n2\n3\n4");
        p.insert(picture());
        p.paste("ngắn");
        let draft = p.draft();
        assert_eq!(draft.shown(), "so [Pasted text #1 +3 lines] [Image #2] ngắn");
        assert_eq!(draft.sent(), "so 1\n2\n3\n4 [Image #2] ngắn");
        assert_eq!(draft.pictures().len(), 1);
        p.editor.select(0..p.editor.text().len());
        assert_eq!(p.copied().unwrap(), draft.sent());
        // Its picture goes with the pill.
        p.editor.select(3..p.editor.text().len());
        p.editor.key(&Key::named("backspace"));
        assert!(p.draft().pictures().is_empty() && p.draft().shown() == "so ");
        // Another draft keeps its own.
        p.set(&Draft::join([
            draft.clone(),
            Draft::plain(""),
            Draft::plain("hai"),
        ]));
        assert_eq!(p.draft().sent(), format!("{}\nhai", draft.sent()));
    }

    #[test]
    fn recalled_with_its_pastes() {
        let (mut p, _dir) = prompt();
        p.paste("1\n2\n3\n4");
        p.insert(picture());
        p.remember(None, 1);
        p.clear();
        p.editor.insert("/nho khoá riêng");
        p.remember(Some("nho"), 2);
        p.clear();
        p.editor.insert("nháp");
        assert!(p.recall(false));
        assert_eq!((p.draft().shown().as_str(), p.command()), ("/nho", None));
        assert!(p.recall(false) && !p.recall(false));
        // The picture is gone: its label stays as text.
        assert_eq!(p.draft().sent(), "1\n2\n3\n4 [Image #2] ");
        assert!(p.recall(true) && p.recall(true) && !p.recall(true));
        assert_eq!(p.draft().shown(), "nháp");
        p.start_search();
        "PAST".chars().for_each(|c| p.search_type(c));
        assert_eq!(
            (p.found(), p.draft().sent().as_str()),
            (1, "1\n2\n3\n4 [Image #2] ")
        );
        p.end_search(false);
        assert_eq!(p.draft().shown(), "nháp");
    }

    #[test]
    fn aside_and_back() {
        let (mut p, _dir) = prompt();
        p.editor.insert("dài");
        assert!(p.toggle_aside() && p.is_empty());
        p.editor.insert("khác");
        p.bring_back();
        assert_eq!(p.draft().shown(), "khác");
        p.clear();
        assert!(!p.toggle_aside());
        assert_eq!(p.draft().shown(), "dài");
    }

    #[test]
    fn mentions() {
        let (mut p, _dir) = prompt();
        p.editor.insert("so @src");
        assert_eq!(p.mention().unwrap().1, "src");
        p.mention_with("src/báo cáo/", true);
        assert_eq!(p.mention(), None);
        p.editor.set("so @src/ với");
        p.editor.move_to("so @src/".len());
        p.mention_with("src/a b.md", false);
        assert_eq!(p.draft().shown(), "so @\"src/a b.md\"  với");
        for text in ["a@b", "/x @a", "@a "] {
            p.editor.set(text);
            assert_eq!(p.mention(), None, "{text}");
        }
        p.editor.set("@a");
        p.dismiss();
        assert_eq!(p.mention(), None);
        p.editor.insert("b");
        p.changed();
        assert!(p.mention().is_some());
    }
}
