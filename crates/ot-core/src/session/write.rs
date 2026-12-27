//! Writing a session. No line reported saved is ever changed; the one exception is a failed append, cut back
//! to where it started (or, when that fails too, the file takes no more writes).

use super::entry::{CompactTrigger, Line, SESSION_FORMAT, SessionInfo, Summary, TurnInfo};
use super::images::{Pending, SESSION_IMAGES_MAX_BYTES, images_dir, stored_bytes, user_images, write_images};
use crate::memory::CardOutcome;
use crate::memory::cards::{CardDraft, CardKind, CardState};
use crate::memory::redaction::RedactItem;
use crate::messages::parts;
use crate::notices::split_notices;
use crate::time::iso;
use crate::tools::registry::strip_images;
use jiff::Timestamp;
use ot_base::config::Config;
use ot_base::js;
use ot_base::paths::Home;
use ot_llm::message::{Content, Message, Part, Role};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The disk operations a write uses, so tests can make one of them fail (a full disk, a file another process
/// holds on Windows).
pub(super) trait Disk: Send + Sync {
    fn append(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?
            .write_all(bytes)
    }

    /// 0 when the file does not exist yet.
    fn size(&self, file: &Path) -> io::Result<u64> {
        match fs::metadata(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
            found => found.map(|m| m.len()),
        }
    }

    /// From `start` to the end.
    fn tail(&self, file: &Path, start: u64) -> io::Result<Vec<u8>> {
        let mut file = File::open(file)?;
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn truncate(&self, file: &Path, size: u64) -> io::Result<()> {
        OpenOptions::new().write(true).open(file)?.set_len(size)
    }
}

struct RealDisk;
impl Disk for RealDisk {}

/// What a write achieved. Writes never fail outright: the UI reports from this instead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    /// Turns this call wrote, including earlier ones it caught up on.
    pub saved: Vec<u32>,
    /// Turns still waiting, oldest first.
    pub pending: Vec<u32>,
    pub pending_compactions: usize,
    pub pending_redactions: usize,
    /// The index line could not be written; retried on the next write.
    pub index_pending: bool,
    /// A failed write could not be cut back: nothing more goes into this file.
    pub stopped: bool,
    /// The latest attempt's error, when anything is still pending or stopped.
    pub error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Turn(u32),
    Compact,
    Redact,
    Card,
}

/// One write waiting: its lines, built when it was queued.
struct Queued {
    kind: Kind,
    lines: Vec<Value>,
    /// Images to store with it, by the line they belong to.
    images: Vec<(usize, Vec<Pending>)>,
    /// A turn's: what the meta and index lines say, and the fallback title.
    turn: Option<TurnMeta>,
}

struct TurnMeta {
    ts: String,
    first_text: String,
    session: SessionInfo,
    provider: Option<String>,
    model: Option<String>,
}

struct State {
    /// Relative path; none until the first turn is on disk.
    file: Option<String>,
    turns: u32,
    title: String,
    /// Turns queued so far, on disk or waiting.
    queued_turns: u32,
    queue: VecDeque<Queued>,
    /// The index line is behind what is on disk.
    index_pending: bool,
    /// What it says besides the counts, from the last turn on disk.
    index: Option<Summary>,
    stopped: bool,
    last_error: Option<String>,
    /// Bytes in this session's image folder; read at the first image written.
    image_bytes: Option<u64>,
    /// Lines of the turn now running, written with it.
    notes: Vec<Value>,
    cards: Vec<Value>,
}

/// The conversation being written. Writes are plain disk calls, one after another.
pub struct Session {
    pub id: String,
    created_at: String,
    home: Home,
    disk: Arc<dyn Disk>,
    state: Mutex<State>,
}

enum WriteError {
    Failed(String),
    /// The file may end in a partial write we cannot remove.
    Stopped(String),
}

/// A read right after a failed write, retried briefly: what holds the file for the write tends to hold it for
/// the read too.
fn retried<T>(read: impl Fn() -> io::Result<T>) -> Option<T> {
    (0..4).find_map(|attempt| {
        std::thread::sleep(Duration::from_millis(20 * attempt));
        read().ok()
    })
}

/// Appends whole lines. A file left ending mid-line by a crash gets a newline first, so the torn line stays
/// alone and unreadable instead of swallowing the first line of this write. With `cut_back`, a failed append
/// is cut back to the size before it.
fn append_lines(disk: &dyn Disk, file: &Path, text: &str, cut_back: bool) -> Result<(), WriteError> {
    let failed = |e: io::Error| WriteError::Failed(e.to_string());
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    let size = disk.size(file).map_err(failed)?;
    let torn = size > 0 && disk.tail(file, size - 1).map_err(failed)?.first() != Some(&b'\n');
    let body = if torn {
        format!("\n{text}")
    } else {
        text.to_owned()
    };
    let Err(error) = disk.append(file, body.as_bytes()) else {
        return Ok(());
    };
    let error = error.to_string();
    if !cut_back {
        return Err(WriteError::Failed(error));
    }
    // Only when the bytes after `size` are a prefix of what we sent: another window's lines there are never
    // cut. What we cannot read back is the same: we cannot tell what landed, so we cut nothing.
    let unread = || WriteError::Stopped(format!("{error}; không đọc lại được file phiên để cắt"));
    let after = retried(|| disk.size(file)).ok_or_else(unread)?;
    if after == size {
        return Err(WriteError::Failed(error));
    }
    let tail = if after > size {
        retried(|| disk.tail(file, size)).ok_or_else(unread)?
    } else {
        Vec::new()
    };
    if tail.is_empty() || !body.as_bytes().starts_with(&tail) {
        return Err(WriteError::Stopped(format!(
            "{error}; file phiên có dữ liệu ghi xen từ nơi khác nên không cắt"
        )));
    }
    match disk.truncate(file, size) {
        Ok(()) => Err(WriteError::Failed(error)),
        Err(e) => Err(WriteError::Stopped(e.to_string())),
    }
}

fn new_id(now: Timestamp) -> String {
    format!("{}-{}", now.strftime("%Y%m%d-%H%M%S"), &ot_base::unique_id()[..4])
}

/// What the user typed, for the fallback title.
fn user_text(message: &Message) -> String {
    match &message.content {
        _ if message.role != Role::User => String::new(),
        Content::Text(text) => split_notices(text).1,
        Content::Parts(_) => {
            let typed = parts(message).iter().filter_map(|p| match p {
                Part::Text(t) if !t.text.trim_start().starts_with("<nhac_nho>") => {
                    Some(split_notices(&t.text).1)
                }
                _ => None,
            });
            typed.collect::<Vec<_>>().join(" ")
        }
    }
}

impl Session {
    pub fn create(home: &Home) -> Self {
        Self::at(home, Timestamp::now())
    }

    /// The folder (YYYY/MM) must agree with the id's timestamp, so both come from one clock.
    fn at(home: &Home, now: Timestamp) -> Self {
        Self::with(home, new_id(now), iso(now), None, None, 0, String::new())
    }

    /// Keeps appending to an existing session file. `last_turn` is the file's own count: the index line can
    /// lag behind it.
    pub fn resume(home: &Home, summary: &Summary, last_turn: u32) -> Self {
        let turns = summary.turns.max(last_turn);
        let (id, created) = (summary.id.clone(), summary.created_at.clone());
        let file = Some(summary.file.clone());
        Self::with(
            home,
            id,
            created,
            file,
            Some(summary.clone()),
            turns,
            summary.title.clone(),
        )
    }

    fn with(
        home: &Home,
        id: String,
        created_at: String,
        file: Option<String>,
        index: Option<Summary>,
        turns: u32,
        title: String,
    ) -> Self {
        let state = State {
            file,
            turns,
            title,
            queued_turns: turns,
            queue: VecDeque::new(),
            index_pending: false,
            index,
            stopped: false,
            last_error: None,
            image_bytes: None,
            notes: Vec::new(),
            cards: Vec::new(),
        };
        Self {
            id,
            created_at,
            home: home.clone(),
            disk: Arc::new(RealDisk),
            state: Mutex::new(state),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn month(&self) -> String {
        format!("{}/{}", &self.created_at[..4], &self.created_at[5..7])
    }

    pub fn title(&self) -> String {
        self.state().title.clone()
    }

    /// Turns on disk.
    pub fn turns(&self) -> u32 {
        self.state().turns
    }

    /// The number the next queued turn gets.
    pub fn next_turn(&self) -> u32 {
        self.state().queued_turns + 1
    }

    /// Something is still to be written.
    pub fn has_pending(&self) -> bool {
        let state = self.state();
        !state.queue.is_empty() || state.index_waiting()
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.state()
            .file
            .as_ref()
            .map(|file| self.home.sessions_dir().join(file))
    }

    /// Folder for this session's side files (subagent transcripts, evidence).
    pub fn dir(&self) -> PathBuf {
        self.home.sessions_dir().join(self.month()).join(&self.id)
    }

    /// Replaces the fallback title with a generated one.
    pub fn set_title(&self, title: &str) -> Receipt {
        let mut state = self.state();
        if !title.trim().is_empty() {
            state.title = title.trim().into();
            // Before any turn landed there is nothing to write yet: the first turn's line uses this title.
            state.index_pending = true;
        }
        self.write(&mut state)
    }

    /// A suggestion card the turn ended with; written with it.
    pub fn note_card(&self, id: &str, card: &CardDraft) {
        let mut state = self.state();
        let turn = state.queued_turns + 1;
        let mut line = Line::new("card", None).with("id", id).with("turn", turn).end();
        if let (Some(line), Value::Object(card)) = (line.as_object_mut(), json!(card)) {
            line.extend(card);
            line.insert("state".into(), json!(CardState::Pending));
        }
        state.cards.push(line);
    }

    /// A card was saved (as what, under which number) or dismissed.
    pub fn append_card_state(&self, card: &CardOutcome) -> Receipt {
        let saved = card
            .saved
            .map(|(group, id): (CardKind, i64)| json!({ "group": group, "id": id }));
        let line = Line::new("card", Some(&iso(Timestamp::now()))).with("id", &card.id);
        self.push(
            Kind::Card,
            line.with("state", card.state).with("saved", saved).end(),
            Vec::new(),
        )
    }

    /// The next turn's user text came from the harness, not from the user.
    pub fn note_harness(&self, text: &str) {
        self.state()
            .notes
            .push(Line::new("harness", None).with("text", text).end());
    }

    /// A chart drawn during the current turn: the model only got a summary, so the picture is kept here.
    pub fn note_chart(&self, call_id: &str, data: &Value) {
        let mut state = self.state();
        // Charts come before the harness lines.
        let at = state.notes.iter().take_while(|n| n["type"] == "chart").count();
        state.notes.insert(
            at,
            Line::new("chart", None)
                .with("callId", call_id)
                .with("data", data)
                .end(),
        );
    }

    /// The history was compacted: `messages` replaces everything before it for the model.
    pub fn append_compact(
        &self,
        trigger: CompactTrigger,
        before: u64,
        after: u64,
        messages: &[Message],
    ) -> Receipt {
        let line = Line::new("compact", Some(&iso(Timestamp::now())))
            .with("trigger", trigger.as_str())
            .with("before", before)
            .with("after", after)
            .with("messages", strip_images(messages, true, true));
        let images = user_images(messages);
        let images = if images.is_empty() {
            Vec::new()
        } else {
            vec![(0, images)]
        };
        self.push(Kind::Compact, line.end(), images)
    }

    /// These memory items were deleted: every block of them before this line is masked when the file is read.
    pub fn append_redaction(&self, items: &[RedactItem]) -> Receipt {
        if items.is_empty() {
            return self.state().receipt(Vec::new());
        }
        let line = Line::new("redact", Some(&iso(Timestamp::now()))).with("items", items);
        self.push(Kind::Redact, line.end(), Vec::new())
    }

    /// Queued after whatever waits. Nothing to say before any turn was queued.
    fn push(&self, kind: Kind, line: Value, images: Vec<(usize, Vec<Pending>)>) -> Receipt {
        let mut state = self.state();
        if state.file.is_none() && state.queued_turns == 0 {
            return state.receipt(Vec::new());
        }
        // A stopped session never writes again: count the line, keep none of its content.
        let (lines, images) = if state.stopped {
            Default::default()
        } else {
            (vec![line], images)
        };
        state.queue.push_back(Queued {
            kind,
            lines,
            images,
            turn: None,
        });
        self.write(&mut state)
    }

    /// Queues one completed turn and writes the queue. Turns are written in order, each once.
    pub fn append_turn(&self, messages: &[Message], session: SessionInfo, info: TurnInfo) -> Receipt {
        let ts = iso(Timestamp::now());
        let mut state = self.state();
        state.queued_turns += 1;
        let turn = state.queued_turns;
        // Screenshots would bloat the file by megabytes per turn: a placeholder, and the image in its own
        // file.
        let stored = strip_images(messages, true, true);
        let line = |message: &Message| Line::new("message", Some(&ts)).with("message", message).end();
        let mut lines: Vec<Value> = stored.iter().map(line).collect();
        let images = messages.iter().enumerate();
        let images = images
            .map(|(i, m)| (i, user_images(std::slice::from_ref(m))))
            .filter(|(_, p)| !p.is_empty());
        let images: Vec<_> = images.collect();
        let notes: Vec<Value> = std::mem::take(&mut state.notes);
        for mut note in notes.into_iter().chain(std::mem::take(&mut state.cards)) {
            if let Some(fields) = note.as_object_mut() {
                fields.shift_insert(1, "ts".into(), ts.as_str().into());
            }
            lines.push(note);
        }
        let recoveries = info.recoveries.iter().enumerate();
        let recoveries = recoveries.map(|(i, kind)| json!({ "kind": kind.as_str(), "attempt": i + 1 }));
        let end = Line::new("turn_end", Some(&ts))
            .with("turn", turn)
            .with("provider", &info.provider)
            .with("model", &info.model)
            .with("contextTokens", info.context_tokens)
            .some("recoveries", recoveries.collect::<Vec<_>>())
            .some("unanswered", info.unanswered)
            .some("retiredTodos", info.retired_todos)
            .some("dataGaps", &info.data_gaps)
            .some("ungrounded", &info.ungrounded);
        lines.push(end.end());
        let first_text = messages
            .iter()
            .map(user_text)
            .find(|t| !t.trim().is_empty())
            .unwrap_or_default();
        let (lines, images) = if state.stopped {
            Default::default()
        } else {
            (lines, images)
        };
        let meta = TurnMeta {
            ts,
            first_text,
            session,
            provider: info.provider,
            model: info.model,
        };
        state.queue.push_back(Queued {
            kind: Kind::Turn(turn),
            lines,
            images,
            turn: Some(meta),
        });
        self.write(&mut state)
    }

    /// Writes whatever is waiting.
    pub fn flush(&self) -> Receipt {
        self.write(&mut self.state())
    }

    /// The meta line goes with the first write that succeeds, so the file always starts with it.
    fn meta_line(&self, info: &SessionInfo) -> Value {
        let skill = |(name, version): &(String, Option<String>)| {
            let mut skill = json!({ "name": name });
            if let Some(version) = version {
                skill["version"] = version.as_str().into();
            }
            skill
        };
        Line::new("meta", None)
            .with("format", SESSION_FORMAT)
            .with("id", &self.id)
            .with("createdAt", &self.created_at)
            .with("cwd", &info.cwd)
            .with("promptVersion", &info.prompt_version)
            .with("skills", info.skills.iter().map(skill).collect::<Vec<_>>())
            .end()
    }

    fn write(&self, state: &mut State) -> Receipt {
        let root = self.home.sessions_dir();
        let mut saved = Vec::new();
        let mut error = None;
        // A part that could not be written blocks those behind it until the next write.
        while let Some(part) = state.queue.front_mut().filter(|_| !state.stopped) {
            let new = state.file.is_none();
            let file = state
                .file
                .clone()
                .unwrap_or_else(|| format!("{}/{}.jsonl", self.month(), self.id));
            // The images first, so a line names only what is on disk.
            let images = std::mem::take(&mut part.images);
            if !images.is_empty() && Config::load(&self.home).flag("sessions.images") != Some(false) {
                let dir = root.join(images_dir(&file));
                let mut used = state.image_bytes.unwrap_or_else(|| stored_bytes(&dir));
                for (line, images) in images {
                    let (refs, written) =
                        write_images(&dir, &images, SESSION_IMAGES_MAX_BYTES.saturating_sub(used));
                    used += written;
                    if !refs.is_empty() {
                        part.lines[line]["images"] = json!(refs);
                    }
                }
                state.image_bytes = Some(used);
            }
            let meta = part
                .turn
                .as_ref()
                .filter(|_| new)
                .map(|turn| self.meta_line(&turn.session));
            let lines: String = meta
                .iter()
                .chain(&part.lines)
                .map(|line| js::stringify(line) + "\n")
                .collect();
            match append_lines(&*self.disk, &root.join(&file), &lines, true) {
                Ok(()) => {}
                Err(WriteError::Failed(e)) => {
                    error = Some(e);
                    break;
                }
                Err(WriteError::Stopped(e)) => {
                    error = Some(e);
                    state.stopped = true;
                    state.queue.iter_mut().for_each(|part| part.lines.clear());
                    break;
                }
            }
            state.file = Some(file.clone());
            let Some(Queued { kind, turn, .. }) = state.queue.pop_front() else {
                break;
            };
            if let (Kind::Turn(number), Some(turn)) = (kind, turn) {
                state.turns += 1;
                saved.push(number);
                if state.title.is_empty() {
                    let text = turn.first_text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let text = js::head(&text, 60);
                    state.title = if text.is_empty() {
                        "(không tiêu đề)"
                    } else {
                        text
                    }
                    .into();
                }
                state.index = Some(Summary {
                    id: self.id.clone(),
                    file,
                    created_at: self.created_at.clone(),
                    updated_at: turn.ts,
                    provider: turn.provider,
                    model: turn.model,
                    cwd: Some(turn.session.cwd),
                    ..Summary::default()
                });
                state.index_pending = true;
            }
        }
        // Written even when a later part failed, so the turns already on disk show in /sessions. Not cut back
        // on failure: a duplicate index line is harmless.
        if state.index_waiting()
            && let Some(index) = &state.index
        {
            let line = Summary {
                title: state.title.clone(),
                turns: state.turns,
                ..index.clone()
            };
            match append_lines(
                &*self.disk,
                &root.join("index.jsonl"),
                &(js::stringify(&json!(line)) + "\n"),
                false,
            ) {
                Ok(()) => state.index_pending = false,
                Err(WriteError::Failed(e) | WriteError::Stopped(e)) => error = error.or(Some(e)),
            }
        }
        // Nothing left failing: an old error must not show up in a later receipt.
        let failing = state.stopped || state.index_waiting() || !state.queue.is_empty();
        state.last_error = error.or(state.last_error.take()).filter(|_| failing);
        state.receipt(saved)
    }
}

impl State {
    /// An index line that could be written but is not yet: none can be before a turn landed.
    fn index_waiting(&self) -> bool {
        self.index_pending && self.file.is_some() && self.index.is_some()
    }

    fn receipt(&self, saved: Vec<u32>) -> Receipt {
        let count = |kind| self.queue.iter().filter(|p| p.kind == kind).count();
        let turn = |p: &Queued| if let Kind::Turn(n) = p.kind { Some(n) } else { None };
        Receipt {
            saved,
            pending: self.queue.iter().filter_map(turn).collect(),
            pending_compactions: count(Kind::Compact),
            pending_redactions: count(Kind::Redact),
            index_pending: self.index_waiting(),
            stopped: self.stopped,
            error: self.last_error.clone(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::{list_sessions, load_session};
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    /// What goes wrong at the next appends to a session file.
    #[derive(Default)]
    struct Faulty(AtomicU8);
    const FULL: u8 = 1;
    /// Half of the bytes land.
    const HALF: u8 = 2;
    /// Half lands and cutting it back fails too.
    const STUCK: u8 = 3;
    /// Another window writes in between.
    const SHARED: u8 = 4;
    const INDEX: u8 = 5;

    impl Disk for Faulty {
        fn append(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
            let how = self.0.load(Ordering::SeqCst);
            let index = file.ends_with("index.jsonl");
            if how == 0 || index != (how == INDEX) {
                return RealDisk.append(file, bytes);
            }
            match how {
                HALF | STUCK => RealDisk.append(file, &bytes[..bytes.len() / 2])?,
                SHARED => RealDisk.append(file, b"{\"type\":\"other\"}\n")?,
                _ => {}
            }
            Err(io::Error::other("đĩa đầy"))
        }

        fn truncate(&self, file: &Path, size: u64) -> io::Result<()> {
            if self.0.load(Ordering::SeqCst) == STUCK {
                return Err(io::Error::other("file đang bị giữ"));
            }
            RealDisk.truncate(file, size)
        }
    }

    struct Bench {
        _dir: tempfile::TempDir,
        home: Home,
        disk: Arc<Faulty>,
        session: Session,
    }

    fn bench() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let disk = Arc::new(Faulty::default());
        let session = Session {
            disk: disk.clone(),
            ..Session::create(&home)
        };
        Bench {
            _dir: dir,
            home,
            disk,
            session,
        }
    }

    impl Bench {
        fn turn(&self, text: &str) -> Receipt {
            let info = SessionInfo {
                cwd: "/w".into(),
                ..SessionInfo::default()
            };
            self.session.append_turn(
                &[Message::user(text), Message::assistant("đáp")],
                info,
                TurnInfo::default(),
            )
        }

        fn fail(&self, how: u8) {
            self.disk.0.store(how, Ordering::SeqCst);
        }

        fn users(&self) -> Vec<String> {
            let loaded =
                futures::executor::block_on(load_session(&self.home, &self.session.id, None)).unwrap();
            loaded
                .messages
                .iter()
                .filter(|m| m.role == Role::User)
                .map(Message::text)
                .collect()
        }

        fn text(&self) -> String {
            fs::read_to_string(self.session.path().unwrap()).unwrap()
        }
    }

    #[test]
    fn a_failed_write_is_caught_up_once() {
        for how in [FULL, HALF] {
            let b = bench();
            b.fail(how);
            let first = b.turn("một");
            assert_eq!(
                (first.pending.clone(), first.stopped, first.error),
                (vec![1], false, Some("đĩa đầy".into()))
            );
            assert!(b.session.path().is_none() && b.session.has_pending());
            b.fail(0);
            let second = b.turn("hai");
            assert_eq!(
                (second.saved, second.pending, second.error),
                (vec![1, 2], vec![], None)
            );
            assert!(b.text().starts_with("{\"type\":\"meta\",\"format\":1,"));
            assert_eq!(
                (b.users(), b.session.title()),
                (vec!["một".into(), "hai".into()], "một".into())
            );
        }
    }

    #[test]
    fn a_write_that_cannot_be_cut_back_stops_the_file() {
        for (how, why) in [(STUCK, "file đang bị giữ"), (SHARED, "ghi xen từ nơi khác")] {
            let b = bench();
            b.turn("một");
            b.fail(how);
            let stopped = b.turn("hai");
            assert!(stopped.stopped && stopped.error.unwrap().contains(why));
            b.fail(0);
            let after = b.text();
            let next = b.session.append_compact(CompactTrigger::Manual, 9, 1, &[]);
            assert_eq!(
                (next.pending, next.pending_compactions, next.stopped),
                (vec![2], 1, true)
            );
            assert_eq!(b.text(), after);
            assert_eq!(b.users()[0], "một");
        }
    }

    #[test]
    fn an_index_line_that_failed_goes_with_the_next_write() {
        let b = bench();
        b.fail(INDEX);
        let first = b.turn("một");
        assert_eq!((first.saved, first.index_pending), (vec![1], true));
        assert!(list_sessions(&b.home, None).is_empty());
        b.fail(0);
        assert!(!b.session.set_title("Tên mới").index_pending);
        assert_eq!(list_sessions(&b.home, None)[0].title, "Tên mới");
    }

    #[test]
    fn a_torn_line_stays_alone() {
        let b = bench();
        b.turn("một");
        let file = b.session.path().unwrap();
        let mut text = b.text();
        text.push_str("{\"type\":\"message\",\"ts\":\"2026");
        fs::write(&file, text).unwrap();
        assert_eq!(b.turn("hai").saved, [2]);
        assert_eq!(b.users(), ["một", "hai"]);
    }

    #[test]
    fn nothing_is_written_before_the_first_turn() {
        let b = bench();
        b.session.append_compact(CompactTrigger::Auto, 1, 1, &[]);
        b.session.append_redaction(&[RedactItem::Lesson {
            id: 1,
            versions: vec![1],
        }]);
        b.session.set_title("Tên");
        assert!(!b.home.sessions_dir().exists() && !b.session.has_pending());
        b.turn("một");
        assert_eq!(list_sessions(&b.home, None)[0].title, "Tên");
    }
}
