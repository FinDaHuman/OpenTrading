//! The conversation's file: writing it without holding up the screen, saying what could not be saved, and
//! opening another one.

use crate::app::{App, Context, Ui};
use crate::chat::{Call, CallState, Item};
use crate::notify::Level;
use ot_core::agent::Done;
use ot_core::compact::tokens_of;
use ot_core::memory::CardOutcome;
use ot_core::memory::cards::{CardDraft, CardKind, CardState};
use ot_core::memory::redaction::{Held, RedactItem, RedactionCheck, redact_history};
use ot_core::permission::auto::ActionLog;
use ot_core::session::transcript::{self, transcript};
use ot_core::session::{
    CompactTrigger, Loaded, Receipt, Session, SessionInfo, TurnInfo, export, list_sessions, load_session,
    title,
};
use ot_core::subagents::SessionRef;
use ot_core::tools::label::label;
use ot_core::turn::failures::gaps_line;
use ot_llm::Message;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tokio::sync::oneshot;

/// How long leaving a session waits for its writes: a disk that hangs must not freeze the app.
const SETTLE: Duration = Duration::from_secs(2);

type Job = Box<dyn FnOnce() + Send>;

/// Writes in order, away from the screen.
struct Writer(mpsc::Sender<Job>);

impl Writer {
    fn start() -> Self {
        let (send, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
        Self(send)
    }
}

pub struct Sessions {
    /// Every session of this run: one object each, so one writer per file.
    opened: Vec<Arc<Session>>,
    writer: Writer,
    /// Turns the user was told are not saved yet; said once they are.
    told: HashMap<String, BTreeSet<u32>>,
    stop_told: HashSet<String>,
    titled: HashSet<String>,
    held_told: HashSet<String>,
    /// Turns of the open session, also those still being written.
    turns: u32,
}

impl Sessions {
    pub fn new(first: Arc<Session>) -> Self {
        Self {
            opened: vec![first],
            writer: Writer::start(),
            told: HashMap::new(),
            stop_told: HashSet::new(),
            titled: HashSet::new(),
            held_told: HashSet::new(),
            turns: 0,
        }
    }

    /// Runs after everything queued so far; None when that takes too long.
    fn after<T: Send + 'static, J: FnOnce() -> T + Send + 'static>(
        &self,
        job: J,
    ) -> impl Future<Output = Option<T>> + Send + use<T, J> {
        let (send, receive) = oneshot::channel();
        let _ = self.writer.0.send(Box::new(move || {
            let _ = send.send(job());
        }));
        async move { tokio::time::timeout(SETTLE, receive).await.ok()?.ok() }
    }
}

fn name(session: &Session) -> String {
    let title = session.title();
    if title.is_empty() {
        session.id.clone()
    } else {
        title
    }
}

fn turns_text(turns: &[u32]) -> String {
    match turns {
        [one] => format!("lượt {one}"),
        [first, .., last] => format!("lượt {first}–{last}"),
        [] => String::new(),
    }
}

fn why(receipt: &Receipt) -> &str {
    receipt.error.as_deref().unwrap_or("lỗi không rõ")
}

/// What stays unsaved when a session is left; None when all of it is on disk.
fn left_behind(session: &Session, receipt: &Receipt) -> Option<String> {
    let mut waiting = Vec::new();
    for (count, what) in [
        (receipt.pending.len(), "lượt"),
        (receipt.pending_compactions, "bản nén hội thoại"),
        (receipt.pending_redactions, "dòng che mục memory đã xoá"),
    ] {
        if count > 0 {
            waiting.push(format!("{count} {what}"));
        }
    }
    let mut parts = Vec::new();
    if !waiting.is_empty() {
        parts.push(format!("còn {} chưa lưu được", waiting.join(" và ")));
    }
    if receipt.index_pending {
        parts.push("chưa vào được danh sách phiên (/sessions)".into());
    }
    if parts.is_empty() && receipt.stopped {
        parts.push("đã ngừng lưu sau lần ghi lỗi".into());
    }
    (!parts.is_empty()).then(|| {
        format!(
            "Phiên \"{}\" {}: {}.",
            name(session),
            parts.join("; "),
            why(receipt)
        )
    })
}

fn same_folder(a: &str, b: &str) -> bool {
    let plain = |p: &str| {
        let p = p.replace('\\', "/").trim_end_matches('/').to_owned();
        if cfg!(windows) { p.to_lowercase() } else { p }
    };
    plain(a) == plain(b)
}

impl App {
    /// Queues a write of the open session and says how it went.
    fn save_later(&self, job: impl FnOnce(&Session) -> Option<Receipt> + Send + 'static) {
        let (session, ui) = (self.session.clone(), self.ui.clone());
        let _ = self.sessions.writer.0.send(Box::new(move || {
            if let Some(receipt) = job(&session) {
                ui.tell(move |app| app.report(&session, &receipt, false));
            }
        }));
    }

    pub fn note_chart(&self, call: &str, data: &Value) {
        let (call, data) = (call.to_owned(), data.clone());
        self.save_later(move |s| {
            s.note_chart(&call, &data);
            None
        });
    }

    /// Text sent in the user's name that a server wrote.
    pub fn note_harness(&self, text: &str) {
        let text = text.to_owned();
        self.save_later(move |s| {
            s.note_harness(&text);
            None
        });
    }

    pub fn record_turn(&mut self, done: &Done) {
        self.sessions.turns += 1;
        let rt = &self.rt;
        let info = SessionInfo {
            cwd: rt.cwd.to_string_lossy().into_owned(),
            prompt_version: Some(rt.harness.prompts.version()),
            skills: rt
                .skills()
                .iter()
                .map(|s| (s.name.clone(), s.version.clone()))
                .collect(),
        };
        let turn = TurnInfo {
            provider: self.provider.clone(),
            model: self.model.clone(),
            context_tokens: Some(done.context_tokens),
            recoveries: done.recoveries.clone(),
            unanswered: done.unanswered,
            retired_todos: done.retired_todos,
            data_gaps: done.data_gaps.clone(),
            ungrounded: done.ungrounded.clone(),
        };
        let messages = done.messages.clone();
        self.save_later(move |s| Some(s.append_turn(&messages, info, turn)));
        if self.sessions.turns == 1 && self.sessions.titled.insert(self.session.id.clone()) {
            let first = done
                .messages
                .iter()
                .map(ot_core::agent::shape::visible_user_text)
                .find(|t| !t.trim().is_empty());
            let (harness, ui, session) = (self.rt.harness.clone(), self.ui.clone(), self.session.clone());
            tokio::spawn(async move {
                if let Some(title) = title::generate(&harness, &first.unwrap_or_default()).await {
                    // For the session it was asked for, whichever is open by now.
                    ui.tell(move |app| {
                        let ui = app.ui.clone();
                        let _ = app.sessions.writer.0.send(Box::new(move || {
                            let receipt = session.set_title(&title);
                            ui.tell(move |app| app.report(&session, &receipt, false));
                        }));
                    });
                }
            });
        }
    }

    pub fn record_compact(
        &mut self,
        trigger: CompactTrigger,
        before: f64,
        after: f64,
        messages: Vec<Message>,
    ) {
        self.save_later(move |s| Some(s.append_compact(trigger, before as u64, after as u64, &messages)));
    }

    pub fn record_redaction(&mut self, items: Vec<RedactItem>) {
        self.save_later(move |s| Some(s.append_redaction(&items)));
    }

    /// Blocks of memory left out of what is sent, said once per reason and session.
    pub fn held_notice(&mut self, held: Option<&Held>) {
        if let Some(text) = held.map(Held::notice)
            && self
                .sessions
                .held_told
                .insert(format!("{} {text}", self.session.id))
        {
            self.info(text);
        }
    }

    /// After something was deleted in /memory: masks the open conversation. While a turn runs the next one
    /// does it.
    pub fn redact_open(&self) {
        if self.is_busy() {
            return;
        }
        let (ui, history, check, epoch) = (
            self.ui.clone(),
            self.history.clone(),
            self.rt.stored(),
            self.epoch,
        );
        tokio::spawn(async move {
            let masked = redact_history(&history, check.as_ref()).await;
            ui.tell(move |app| {
                if app.epoch == epoch && !app.is_busy() && app.history == history && !masked.record.is_empty()
                {
                    app.history = masked.kept;
                    app.record_redaction(masked.record);
                }
            });
        });
    }

    /// What one write leaves to say. `leaving`: only good news, the rest is summed up.
    fn report(&mut self, session: &Arc<Session>, receipt: &Receipt, leaving: bool) {
        let here = session.id == self.session.id && !leaving;
        let own = |text: String| {
            if here {
                crate::app::capitalized(&text)
            } else {
                format!("Phiên \"{}\": {text}", name(session))
            }
        };
        let later = if here {
            "Sẽ thử lại ở lượt sau."
        } else {
            "Sẽ thử lại khi thoát hoặc khi mở lại phiên này."
        };
        let told = self.sessions.told.entry(session.id.clone()).or_default();
        let landed: Vec<u32> = told
            .iter()
            .copied()
            .filter(|t| *t <= session.turns() || receipt.saved.contains(t))
            .collect();
        told.retain(|t| !landed.contains(t));
        let mut lines = Vec::new();
        if !landed.is_empty() {
            lines.push(Item::Info(own(format!("đã lưu bù {}.", turns_text(&landed)))));
        }
        if receipt.stopped {
            if self.sessions.stop_told.insert(session.id.clone()) {
                let from = receipt
                    .pending
                    .first()
                    .map(|t| format!(" từ lượt {t}"))
                    .unwrap_or_default();
                lines.push(Item::Error(format!(
                    "Ngừng lưu phiên \"{}\"{from}: không khôi phục được file sau lần ghi lỗi ({}). Các lượt sau của phiên này không được lưu.",
                    name(session),
                    why(receipt)
                )));
            }
        } else if !leaving {
            let failed = if !receipt.pending.is_empty() {
                told.extend(&receipt.pending);
                Some(format!("chưa lưu được {}", turns_text(&receipt.pending)))
            } else if receipt.pending_compactions > 0 {
                Some("chưa lưu được bản nén hội thoại".into())
            } else if receipt.pending_redactions > 0 {
                Some("chưa lưu được dòng che mục memory đã xoá".into())
            } else {
                None
            };
            lines.extend(failed.map(|what| Item::Error(own(format!("{what}: {}. {later}", why(receipt))))));
            if receipt.index_pending {
                lines.push(Item::Error(own(format!(
                    "đã lưu lượt nhưng chưa cập nhật được danh sách phiên: {}. Sẽ thử lại.",
                    why(receipt)
                ))));
            }
        }
        lines.into_iter().for_each(|line| self.push(line));
    }

    /// Lines to print once the terminal is back, for what did not get saved.
    pub fn settle_all(&self) -> impl Future<Output = Vec<String>> + Send + use<> {
        let sessions = self.sessions.opened.clone();
        let count = sessions.len();
        let work = self.sessions.after(move || {
            let flush = |s: &Arc<Session>| left_behind(s, &s.flush());
            sessions.iter().filter_map(flush).collect::<Vec<_>>()
        });
        let current = name(&self.session);
        async move {
            work.await.unwrap_or_else(|| {
                let _ = count;
                vec![format!("Phiên \"{current}\": chưa ghi xong trong 2 giây khi thoát; lượt cuối có thể chưa được lưu.")]
            })
        }
    }

    // ---- cards

    pub fn card_outcomes(&self) -> Vec<CardOutcome> {
        let outcome = |item: &Item| {
            let Item::Card {
                id,
                card,
                state,
                saved,
            } = item
            else {
                return None;
            };
            Some(CardOutcome {
                id: id.clone(),
                kind: card.kind,
                state: *state,
                saved: *saved,
            })
        };
        self.chat
            .entries()
            .iter()
            .filter_map(|e| outcome(&e.item))
            .collect()
    }

    pub fn pending_cards(&self) -> Vec<(String, CardDraft)> {
        let pending = |item: &Item| {
            let Item::Card {
                id,
                card,
                state: CardState::Pending,
                ..
            } = item
            else {
                return None;
            };
            Some((id.clone(), (**card).clone()))
        };
        self.chat
            .entries()
            .iter()
            .filter_map(|e| pending(&e.item))
            .collect()
    }

    /// The card an answer ended with, written with its turn. None when it says again what still waits or was
    /// dismissed.
    pub fn take_card(&mut self, draft: &CardDraft) -> Option<(String, CardDraft)> {
        let fold = |t: &Option<String>| {
            t.as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let key = |c: &CardDraft| {
            let kind = if c.kind == CardKind::Lesson {
                "lesson"
            } else {
                "rule"
            };
            [kind.to_owned(), fold(&c.text), fold(&c.title), fold(&c.summary)].join("|")
        };
        let own = key(draft);
        let same = |item: &Item| matches!(item, Item::Card { card, state, .. } if *state != CardState::Saved && key(card) == own);
        if self.chat.entries().iter().any(|e| same(&e.item)) {
            return None;
        }
        let hash = format!("{:x}", Sha1::digest(&own));
        let id = format!("the-{}-{}", self.sessions.turns + 1, &hash[..4]);
        let (card, noted) = (draft.clone(), id.clone());
        self.save_later(move |s| {
            s.note_card(&noted, &card);
            None
        });
        Some((id, draft.clone()))
    }

    pub fn show_card(&mut self, id: String, card: CardDraft) {
        self.push(Item::Card {
            id: id.clone(),
            card: Box::new(card.clone()),
            state: CardState::Pending,
            saved: None,
        });
        if ot_core::memory::settings::cards_auto_save(&self.config)
            && let Some((kind, number)) = self.save_card_now(&card)
        {
            self.set_card(&id, CardState::Saved, Some((kind, number)));
            let what = if kind == CardKind::Style {
                "cách trình bày"
            } else {
                "ràng buộc"
            };
            self.say(
                Level::Info,
                format!("Đã tự lưu {what} #{number}: đúng nguyên văn lời bạn gõ (tắt trong /config)."),
            );
        }
    }

    pub fn set_card(&mut self, id: &str, next: CardState, number: Option<(CardKind, i64)>) {
        let found = self.chat.entries().iter().find_map(|e| match &e.item {
            Item::Card { id: own, card, .. } if own == id => Some((e.id, card.kind)),
            _ => None,
        });
        let Some((entry, kind)) = found else {
            return;
        };
        self.chat.edit(entry, |item| {
            if let Item::Card { state, saved, .. } = item {
                (*state, *saved) = (next, number);
            }
        });
        let outcome = CardOutcome {
            id: id.to_owned(),
            kind,
            state: next,
            saved: number,
        };
        self.save_later(move |s| Some(s.append_card_state(&outcome)));
    }

    // ---- other sessions

    /// Subagents, results and temp files go with the open session. `history`: a resumed one, whose names for
    /// results must not be used again.
    pub fn attach_session(&self, history: &str) {
        let (rt, session) = (&self.rt, &self.session);
        rt.attach_session(Some(SessionRef {
            id: session.id.clone(),
            dir: session.dir(),
        }));
        if let Some(pad) = &rt.workspace.scratch {
            pad.attach(&session.id);
        }
        rt.registry
            .results
            .use_session(&session.id, history, Some(&session.dir()));
    }

    fn forget(&mut self) {
        self.epoch += 1;
        self.cancel.cancel();
        // Runs first: they start no new agent while their own stop.
        self.rt.desk.stop_all();
        self.rt.subagents.stop_all();
        self.asks.remove(&crate::dialogs::Ask::Hold);
        self.work = None;
        self.stream = Default::default();
        self.chat.clear();
        (self.agents, self.runs) = Default::default();
        (self.queue, self.results, self.results_wait) = Default::default();
        self.amended = None;
        (self.history, self.clock, self.live_todos) = Default::default();
        self.context = Context::default();
        (self.idle_since, self.idle_spent) = (self.now(), false);
        self.rt.history.new_conversation();
    }

    /// Before another session opens: waits, not for long, and returns what to say after.
    fn leave(&self) -> impl Future<Output = Option<Item>> + Send + use<> {
        let session = self.session.clone();
        let label = name(&session);
        let (ui, kept) = (self.ui.clone(), session.clone());
        let work = self.sessions.after(move || {
            let receipt = kept.flush();
            let left = left_behind(&kept, &receipt);
            ui.tell(move |app| app.report(&kept, &receipt, true));
            left
        });
        async move {
            match work.await {
                Some(left) => left.map(Item::Error),
                None => Some(Item::Info(format!(
                    "Phiên \"{label}\" chưa ghi xong; sẽ ghi tiếp ở nền và báo khi xong."
                ))),
            }
        }
    }

    /// /new.
    pub fn new_session(&mut self) {
        let left = self.leave();
        self.session = Arc::new(Session::create(&self.rt.harness.home));
        self.sessions.opened.push(self.session.clone());
        self.sessions.turns = 0;
        self.forget();
        if let Some(auto) = &self.rt.permissions.auto {
            auto.reset(ActionLog::default());
        }
        self.attach_session("");
        let ui = self.ui.clone();
        tokio::spawn(async move {
            if let Some(line) = left.await {
                ui.tell(move |app| app.push(line));
            }
            // Now that the one just left is on disk.
            ui.tell(App::load_home);
        });
    }

    /// `target`: an id or its start, or "latest" for this folder's newest.
    pub fn resume(&mut self, target: String) {
        let opened = self.sessions.opened.clone();
        let (home, cwd, ui) = (self.rt.harness.home.clone(), self.rt.cwd.clone(), self.ui.clone());
        let (check, current) = (self.rt.stored(), self.session.id.clone());
        tokio::spawn(async move {
            let id = {
                let home = home.clone();
                tokio::task::spawn_blocking(move || {
                    if target == "latest" {
                        return list_sessions(&home, Some(&cwd))
                            .first()
                            .map(|s| s.id.clone())
                            .ok_or_else(|| "Chưa có phiên nào ở thư mục này để mở lại. /sessions → tab để xem phiên ở thư mục khác.".to_owned());
                    }
                    let mut ids: BTreeSet<String> = list_sessions(&home, None).into_iter().map(|s| s.id).collect();
                    ids.extend(opened.iter().map(|s| s.id.clone()));
                    if ids.contains(&target) {
                        return Ok(target);
                    }
                    ids.retain(|id| id.starts_with(&target));
                    let ids: Vec<String> = ids.into_iter().collect();
                    match ids.as_slice() {
                        [one] => Ok(one.clone()),
                        [] => Err(format!("Không tìm thấy phiên \"{target}\". Gõ /sessions để xem danh sách.")),
                        many => Err(format!("Tiền tố \"{target}\" khớp {} phiên: {}. Dùng id dài hơn.", many.len(), many[..many.len().min(5)].join(", "))),
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            };
            let opened = match id {
                Ok(id) if id == current => return,
                Ok(id) => open(&ui, &home, &id, check.as_ref()).await,
                Err(error) => Err(error),
            };
            ui.tell(move |app| match opened {
                Ok((session, loaded, left)) => app.opened(session, loaded, left),
                Err(error) => {
                    app.fail(error.clone());
                    if app.chat.is_empty() {
                        app.push(Item::Info(error));
                    }
                }
            });
        });
    }

    fn opened(&mut self, session: Arc<Session>, loaded: Loaded, left: Option<Item>) {
        self.session = session;
        if !self.sessions.opened.iter().any(|s| s.id == self.session.id) {
            self.sessions.opened.push(self.session.clone());
        }
        self.sessions.turns = self.session.next_turn().saturating_sub(1);
        self.forget();
        let shown = serde_json::to_string(&loaded.display).unwrap_or_default();
        self.attach_session(&shown);
        if let Some(auto) = &self.rt.permissions.auto {
            auto.reset(ActionLog::of(&loaded.display, &self.rt.registry, &loaded.harness));
        }
        left.into_iter().for_each(|line| self.push(line));
        let summary = &loaded.summary;
        self.info(format!(
            "Mở lại phiên \"{}\" · {} lượt",
            summary.title,
            self.session.turns()
        ));
        let cwd = self.rt.cwd.to_string_lossy().into_owned();
        if let Some(from) = loaded
            .meta
            .as_ref()
            .map(|m| m.cwd.clone())
            .filter(|c| !c.is_empty() && !same_folder(c, &cwd))
        {
            self.info(format!(
                "Phiên này tạo ở {from}; workspace bây giờ là thư mục đang mở ({}).",
                self.rt.workspace.primary
            ));
        }
        if !loaded.confirmed.is_empty() {
            self.info(format!(
                "Đã che {} mục memory đã xoá trong phiên này.",
                loaded.confirmed.len()
            ));
            self.record_redaction(loaded.confirmed.clone());
        }
        self.held_notice(loaded.held.as_ref());
        if loaded.patched > 0 {
            self.info(format!(
                "{} lần gọi tool bị ngắt ở phiên trước đã được đánh dấu là lỗi.",
                loaded.patched
            ));
        }
        if let (Some(provider), Some(model)) = (&summary.provider, &summary.model)
            && (self.provider.as_ref(), self.model.as_ref()) != (Some(provider), Some(model))
        {
            let now = self
                .provider
                .clone()
                .map(|p| self.provider_name(&p))
                .unwrap_or_default();
            self.info(format!(
                "Phiên này được tạo với {} · {model}; đang dùng {now} · {}.",
                self.provider_name(provider),
                self.model.as_deref().unwrap_or("chưa chọn")
            ));
        }
        self.show_history(&loaded);
        self.context.tokens = loaded
            .context_tokens
            .map(|n| n as f64)
            .or_else(|| Some(tokens_of(&loaded.messages) as f64));
        self.context.estimated = loaded.context_tokens.is_none();
        self.history = loaded.messages;
        self.chat.go_to_end();
        self.prune_scratch();
    }

    /// The conversation as it was on screen, with the cards and lines between its turns.
    fn show_history(&mut self, loaded: &Loaded) {
        let mut between: Vec<(usize, u8, Item)> = Vec::new();
        between.extend(
            loaded
                .gaps
                .iter()
                .map(|g| (g.at, 0, Item::Info(gaps_line(&g.gaps)))),
        );
        between.extend(loaded.cards.iter().map(|c| {
            let item = Item::Card {
                id: c.id.clone(),
                card: Box::new(c.card.clone()),
                state: c.state,
                saved: c.saved,
            };
            (c.at, 1, item)
        }));
        between.sort_by_key(|(at, order, _)| (*at, *order));
        let mut from = 0;
        for (at, _, item) in between {
            let at = at.clamp(from, loaded.display.len());
            self.show_messages(&loaded.display[from..at], loaded);
            self.push(item);
            from = at;
        }
        self.show_messages(&loaded.display[from..], loaded);
    }

    fn show_messages(&mut self, messages: &[Message], loaded: &Loaded) {
        for item in transcript(messages) {
            let item = match item {
                transcript::Item::User { text, files } => {
                    self.push(Item::User { text, files });
                    Item::Steps
                }
                transcript::Item::Assistant(text) => Item::Answer { text, done: true },
                transcript::Item::Reasoning(text) => Item::Thought {
                    text,
                    done: true,
                    started: None,
                    millis: None,
                },
                transcript::Item::Compact(summary) => Item::Compacted {
                    summary: Some(summary),
                    sizes: None,
                    pruned: 0,
                },
                transcript::Item::Note(text) => Item::Info(text),
                transcript::Item::AgentNotice(n) => Item::Notice {
                    good: match n.status.as_str() {
                        "xong" | "done" | "completed" => Some(true),
                        "lỗi" | "failed" => Some(false),
                        _ => None,
                    },
                    text: format!(
                        "Subagent nền {} ({}) · {} · {}",
                        n.kind, n.description, n.status, n.stats
                    ),
                },
                transcript::Item::Tool {
                    call_id,
                    name,
                    input,
                    ok,
                    output,
                } => {
                    let label = label(&self.rt.registry, &name, &input);
                    let chart = loaded.charts.get(&call_id).cloned();
                    let title = self.title_of(&name);
                    let reads = self.reads(&name);
                    let call = Call {
                        source: crate::chat::source_of(
                            &output,
                            ok && crate::turn::names_sources(&self.rt.registry, &name),
                        ),
                        reads,
                        id: call_id,
                        name,
                        label,
                        title,
                        state: if ok { CallState::Ok } else { CallState::Failed },
                        output,
                        millis: None,
                        decision: None,
                        step: None,
                    };
                    self.push(Item::Tool(call));
                    if let Some(chart) = chart {
                        self.push_chart(&chart);
                    }
                    continue;
                }
            };
            self.push(item);
        }
    }

    /// The whole conversation as Markdown, read back from its file so that turns before a compaction are in
    /// it: how many turns, the text, and what is missing.
    pub fn transcript(&mut self, then: impl FnOnce(&mut Self, u32, String) + Send + 'static) {
        if self.is_busy() {
            self.warn("Đang trả lời; chờ xong rồi lưu hội thoại.");
            return;
        }
        let kept = self.session.clone();
        let settled = self.sessions.after(move || left_behind(&kept, &kept.flush()));
        let (session, rt, ui) = (self.session.clone(), self.rt.clone(), self.ui.clone());
        tokio::spawn(async move {
            let missing = settled
                .await
                .unwrap_or_else(|| Some("Phiên chưa ghi xong; bản lưu có thể thiếu lượt cuối.".into()));
            if session.path().is_none() {
                ui.tell(move |app| match missing {
                    Some(missing) => app.fail(missing),
                    None => app.say(Level::Info, "Chưa có lượt nào để lưu."),
                });
                return;
            }
            let check = rt.stored();
            let loaded = load_session(&rt.harness.home, &session.id, Some(check.as_ref())).await;
            ui.tell(move |app| match loaded {
                Ok(loaded) => {
                    app.held_notice(loaded.held.as_ref());
                    let text = export::markdown(&loaded, |name, input| label(&app.rt.registry, name, input));
                    if let Some(missing) = missing {
                        app.push(Item::Error(format!("{missing} Bản lưu thiếu phần đó.")));
                    }
                    then(app, session.turns(), text);
                }
                Err(error) => app.fail(missing.unwrap_or(error)),
            });
        });
    }

    pub fn export(&mut self, args: &str) {
        let (home, cwd) = (self.rt.harness.home.clone(), self.rt.cwd.clone());
        let (file, over): (PathBuf, bool) = export::export_path(&home, args, &cwd, &self.session.id);
        self.transcript(
            move |app, turns, text| match export::write_export(&file, &text, over) {
                Ok(()) => app.info(format!("✓ Đã lưu hội thoại ({turns} lượt): {}", file.display())),
                Err(error) => app.error(format!("Không xuất được hội thoại: {error}")),
            },
        );
    }
}

type Opened = (Arc<Session>, Loaded, Option<Item>);

async fn open(ui: &Ui, home: &ot_base::Home, id: &str, check: &dyn RedactionCheck) -> Result<Opened, String> {
    let gone = || "OpenTrading đang thoát.".to_owned();
    let wanted = id.to_owned();
    let live = ui
        .ask(move |app| {
            let session = app.sessions.opened.iter().find(|s| s.id == wanted).cloned()?;
            let kept = session.clone();
            Some((
                session,
                app.sessions
                    .after(move || (left_behind(&kept, &kept.flush()), kept.flush().stopped)),
            ))
        })
        .await
        .ok_or_else(gone)?;
    let mut writer = None;
    if let Some((session, settled)) = live {
        // Read back now it would lack what is still to be written.
        let label = name(&session);
        match settled.await {
            Some((_, true)) => {
                return Err(format!(
                    "Phiên \"{label}\" đã ngừng lưu trong lần chạy này nên không mở lại được; phần đã lưu sẽ mở lại được sau khi khởi động lại OpenTrading."
                ));
            }
            Some((None, _)) => writer = Some(session),
            Some((Some(left), _)) => {
                return Err(format!("{left} Mở lại bây giờ sẽ thiếu phần đó; thử lại sau."));
            }
            None => {
                return Err(format!(
                    "Phiên \"{label}\" chưa ghi xong. Mở lại bây giờ sẽ thiếu phần đó; thử lại sau."
                ));
            }
        }
    }
    let left = ui.ask(|app| app.leave()).await.ok_or_else(gone)?.await;
    let loaded = load_session(home, id, Some(check)).await?;
    let session =
        writer.unwrap_or_else(|| Arc::new(Session::resume(home, &loaded.summary, loaded.last_turn)));
    Ok((session, loaded, left))
}
