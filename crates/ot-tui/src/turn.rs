//! One message to its answer: compacting first when the conversation is nearly full, the card when something
//! the turn is bound by cannot be read, once more after an overflow, and what waited meanwhile.

use crate::app::{App, Ui};
use crate::attention::Kind;
use crate::cache;
use crate::chat::{Call, CallState, Item};
use crate::dialogs::{Ask, choice};
use crate::prompt::Draft;
use crate::ui::text::one_line;
use crate::work;
use ot_core::agent::{self, Done, Event, Outcome, Turn, TurnError};
use ot_core::compact::{
    AutoCompact, COMPACT_LEAN_TOKENS, CompactOptions, Compacted, MAX_AUTO_FAILURES, compact_history,
    compact_prompt, format_compact_summary, idle_compact_settings, prune_attachments_for_request,
    should_auto_compact, tokens_of,
};
use ot_core::desk::keyword::{OptIn, reminder, skipped_note};
use ot_core::desk::tool::DESK_RUN;
use ot_core::memory::binding::Sources;
use ot_core::memory::cards::{CardDraft, CardFilter};
use ot_core::memory::redaction::redact_history;
use ot_core::mentions::attach;
use ot_core::notices::notices_message;
use ot_core::reminder::REMINDER_TAG;
use ot_core::session::CompactTrigger;
use ot_core::tools::def::Image;
use ot_core::tools::todos::{TODO_WRITE, todos_of};
use ot_core::turn::stop_gate::strip_echoes;
use ot_llm::tokens::{IMAGE_TOKENS, estimate, is_context_overflow};
use std::collections::HashMap;
use std::sync::Arc;

pub use work::Work;

/// A message to send.
#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    pub text: String,
    /// What the conversation shows.
    pub display: String,
    pub images: Vec<Image>,
    /// Harness text, such as a background result: no line of the user's.
    pub notice: bool,
    pub desk: Option<OptIn>,
    /// What the box held, to put back when it is not sent after all.
    pub draft: Draft,
    /// The background results it carries.
    pub results: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Auto,
    Manual,
    /// The user has been away.
    Idle,
}

/// Where the conversation stood when a model request began.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    last: u64,
    answer: Option<(u64, usize)>,
}

/// The answer being written.
#[derive(Default)]
pub struct Stream {
    answer: Option<u64>,
    thought: Option<u64>,
    /// The reasoning this step wrote last: another block right after it goes on there.
    last_thought: Option<u64>,
    /// Words not on screen yet: they flow in a few at a time.
    waiting: String,
    cards: CardFilter,
    card: Option<CardDraft>,
    /// Before the request before the last, before the last, and now.
    marks: [Mark; 3],
    todos: HashMap<String, serde_json::Value>,
    turn_cache: Option<cache::Turn>,
    overflow: bool,
    failed: bool,
    desk_started: bool,
}

impl Stream {
    pub fn has_text(&self) -> bool {
        !self.waiting.is_empty()
    }
}

/// Turns shorter than this end without a line saying so.
const DONE_LINE: i64 = 5000;

/// Sent after a turn that ran tools and then overflowed, once the conversation was compacted.
fn go_on() -> String {
    format!(
        "<{REMINDER_TAG}>\nLượt trước bị ngắt vì hội thoại quá dài cho model; harness đã nén hội thoại. Tiếp tục yêu cầu gần nhất của người dùng từ chỗ đã làm được, không gọi lại tool đã có kết quả.\n</{REMINDER_TAG}>"
    )
}

enum Ended {
    Ok(bool),
    /// Too long for the model. False: nothing ran yet, so the same message goes again.
    TooLong {
        ran: bool,
    },
    /// Not sent, with a card to answer; None when the user had stopped it, or no choice would help.
    Held(Option<(Sources, String)>),
}

/// The way of one message through the app.
#[derive(Clone)]
struct Flow {
    ui: Ui,
    epoch: u64,
}

impl Flow {
    /// None once another conversation began.
    async fn with<T: Send + 'static>(&self, act: impl FnOnce(&mut App) -> T + Send + 'static) -> Option<T> {
        let epoch = self.epoch;
        self.ui
            .ask(move |app| (app.epoch == epoch).then(|| act(app)))
            .await
            .flatten()
    }

    async fn go(&self, msg: &Outgoing) -> Option<bool> {
        let extra = estimate(&msg.text) + msg.images.len() as u64 * IMAGE_TOKENS;
        let (recover, projected) = self
            .with(move |app| {
                // Files attached turns ago are sent again with every request: they go once they add up.
                if let Some((messages, count, tokens)) =
                    prune_attachments_for_request(&app.history, app.context.tokens)
                {
                    app.history = messages;
                    (app.context.tokens, app.context.estimated) = (tokens, true);
                    app.say(
                        Default::default(),
                        format!("Đã dọn nội dung {count} file gắn ở các lượt cũ để tiết kiệm context."),
                    );
                }
                let size = app
                    .context
                    .tokens
                    .unwrap_or_else(|| tokens_of(&app.history) as f64)
                    + extra as f64;
                let full = should_auto_compact(&AutoCompact {
                    context_tokens: size,
                    limits: app.limits(),
                    floor: app.context.floor,
                    failures: app.context.failures,
                    disabled: !app.compacts_itself(),
                });
                (app.compacts_itself(), full.then_some(size))
            })
            .await?;
        if projected.is_some() {
            // False only when the user stopped it: then the message does not go either.
            if !self.compact(Trigger::Auto, None, projected, false).await? {
                let msg = msg.clone();
                self.with(move |app| app.return_words(msg)).await?;
                return Some(false);
            }
        }
        let ran = match self.ask_until_sent(msg, recover, false).await? {
            Ended::Ok(ok) => return Some(ok),
            Ended::Held(_) => return Some(false),
            Ended::TooLong { ran } => ran,
        };
        // The provider said it does not fit: compact below the threshold too, then once more. What already
        // ran is kept and goes on, so nothing runs twice.
        let size = self.with(|app| tokens_of(&app.history)).await?;
        if !self.compact(Trigger::Auto, None, None, true).await? {
            if !ran {
                let msg = msg.clone();
                self.with(move |app| app.give_back(msg)).await?;
            }
            return Some(false);
        }
        let smaller = self.with(move |app| {
            let smaller = tokens_of(&app.history) < size;
            if !smaller {
                app.info("Không nén được hội thoại để gửi lại: gõ /compact với hướng dẫn ngắn hơn, hoặc /new để bắt đầu phiên mới.");
            }
            smaller
        });
        if !smaller.await? {
            return Some(false);
        }
        let again = if ran {
            let rest = Outgoing {
                text: go_on(),
                notice: true,
                ..Outgoing::default()
            };
            self.ask_until_sent(&rest, false, false).await?
        } else {
            self.ask_until_sent(msg, false, true).await?
        };
        Some(matches!(again, Ended::Ok(true)))
    }

    /// A turn, and its card while something it is bound by cannot be read.
    async fn ask_until_sent(&self, msg: &Outgoing, recover: bool, mut again: bool) -> Option<Ended> {
        let mut waive = Sources::default();
        loop {
            let ended = self.once(msg, recover, again, waive).await?;
            let Ended::Held(card) = ended else {
                return Some(ended);
            };
            let answer = match card {
                None => choice::Hold::Cancel,
                Some((failed, text)) => {
                    let (send, receive) = tokio::sync::oneshot::channel();
                    self.with(move |app| {
                        let now = app.now();
                        app.asks
                            .insert(Ask::Hold, Box::new(choice::hold(&text, failed, send, now)));
                    })
                    .await?;
                    let answer = receive.await.unwrap_or(choice::Hold::Cancel);
                    if answer == choice::Hold::Waive {
                        // Only what failed is left out.
                        waive.profile |= failed.profile;
                        waive.constraints |= failed.constraints;
                    }
                    answer
                }
            };
            if answer == choice::Hold::Cancel {
                let msg = msg.clone();
                self.with(move |app| app.give_back(msg)).await?;
                return Some(Ended::Held(None));
            }
            again = true;
        }
    }

    async fn once(&self, msg: &Outgoing, recover: bool, again: bool, waive: Sources) -> Option<Ended> {
        let begun = {
            let msg = msg.clone();
            self.with(move |app| app.begin(&msg, again, waive)).await?
        };
        let (mut turn, line) = begun;
        let cancel = turn.cancel.clone();
        let scratch = self.with(|app| app.rt.workspace.scratch.clone()).await?;
        if let Some(pad) = scratch {
            let _ = tokio::task::spawn_blocking(move || pad.ensure()).await;
        }
        if !msg.notice && msg.display.contains('@') {
            let sees = self
                .with(|app| {
                    (
                        app.rt.workspace.clone(),
                        app.rt.files.clone(),
                        app.target().is_some_and(|t| agent::accepts_images(&t)),
                        app.history.clone(),
                    )
                })
                .await?;
            let (workspace, state, images, history) = sees;
            let (text, stop) = (msg.display.clone(), cancel.clone());
            let read = tokio::task::spawn_blocking(move || {
                attach(&text, &workspace, &state, &history, images, &stop)
            })
            .await;
            if let Ok(found) = read {
                turn.attachments = found.parts;
                turn.images.extend(found.images);
                self.with(move |app| {
                    if let Some(line) = line.filter(|_| !found.files.is_empty()) {
                        app.chat.edit(line, |item| {
                            if let Item::User { files, .. } = item {
                                *files = found.files;
                            }
                        });
                    }
                })
                .await?;
            }
        }
        let (ui, epoch) = (self.ui.clone(), self.epoch);
        let emit = Arc::new(move |event| {
            ui.tell(move |app| {
                if app.epoch == epoch {
                    app.on_event(event, recover);
                }
            });
        });
        let result = agent::run(turn, emit).await;
        let (desk, notice) = (msg.desk, msg.notice);
        let stopped = cancel.is_cancelled();
        self.with(move |app| app.end(result, desk, notice, stopped)).await
    }

    /// False when it failed or was stopped; the conversation is then as it was, or only pruned.
    async fn compact(
        &self,
        trigger: Trigger,
        instructions: Option<String>,
        projected: Option<f64>,
        force: bool,
    ) -> Option<bool> {
        let manual = trigger == Trigger::Manual;
        let begun = self
            .with(move |app| {
                app.cancel = tokio_util::sync::CancellationToken::new();
                app.work = Some(Work::compacting(app.now()));
                let mut turn = app.turn(String::new());
                turn.cancel = app.cancel.clone();
                (
                    app.history.clone(),
                    app.context.tokens,
                    app.limits(),
                    idle_compact_settings(&app.config),
                    app.rt.stored(),
                    turn,
                )
            })
            .await?;
        let (history, tokens, limits, (idle_minutes, idle_tokens), check, turn) = begun;
        let cancel = turn.cancel.clone();
        // The summary must not carry what the user deleted.
        let masked = redact_history(&history, check.as_ref()).await;
        if cancel.is_cancelled() {
            return self.with(|app| app.stopped_compacting()).await;
        }
        let sent = masked.sent.clone();
        self.with(move |app| {
            if !masked.record.is_empty() {
                app.history = masked.kept;
                app.record_redaction(masked.record);
            }
            app.held_notice(masked.held.as_ref());
        })
        .await?;
        let ui = self.clone();
        let options = CompactOptions {
            context_tokens: projected.or(tokens),
            limits,
            manual: manual || force,
            summarize_above: (trigger == Trigger::Idle).then_some(idle_tokens),
            instructions: instructions.as_deref(),
        };
        let result = compact_history(&sent, options, |head, extra| async move {
            ui.with(move |app| {
                app.info(match trigger {
                    Trigger::Auto => "Context gần đầy: đang tóm tắt phần đầu hội thoại (dùng 1 request)…".into(),
                    Trigger::Idle => format!("Bạn vắng {idle_minutes} phút: đang tóm tắt phần đầu hội thoại để tin nhắn sau không phải gửi lại toàn bộ (dùng 1 request)…"),
                    Trigger::Manual => "Đang tóm tắt hội thoại (dùng 1 request)…".into(),
                });
            })
            .await;
            let prompt = compact_prompt(extra.as_deref(), tokens_of(&head) > COMPACT_LEAN_TOKENS);
            let text = agent::summarize(&turn, &head, &prompt).await?;
            format_compact_summary(&text).ok_or_else(|| "Bản tóm tắt bị cắt giữa chừng; hội thoại giữ nguyên.".to_owned())
        })
        .await;
        let stopped = cancel.is_cancelled();
        self.with(move |app| {
            if stopped {
                app.stopped_compacting()
            } else {
                app.compacted(trigger, result)
            }
        })
        .await
    }
}

/// Whether a tool's word on where its data came from counts. A server that is away when a session is opened again gets
/// the benefit of the doubt.
pub fn names_sources(registry: &ot_core::tools::ToolRegistry, name: &str) -> bool {
    name.starts_with("mcp__") && registry.get(name).is_none_or(|def| def.source_envelope)
}

impl App {
    /// A turn with what every request of this conversation carries.
    pub fn turn(&self, input: String) -> Turn {
        let mut turn = self.rt.turn(input);
        turn.history.clone_from(&self.history);
        turn.sticky.clone_from(&self.sticky);
        turn.prev_clock.clone_from(&self.clock);
        turn.session_id.clone_from(&self.session.id);
        turn.conversation = Some(self.session.id.clone());
        turn.cards = self.rt.memory().is_some() && ot_core::memory::settings::cards_on(&self.config);
        turn.card_outcomes = self.card_outcomes();
        turn
    }

    /// Sends a message now, or after what runs.
    pub fn send(&mut self, mut msg: Outgoing) {
        if self.is_busy() {
            self.queue.push(msg);
            return;
        }
        self.idle_spent = false;
        if !msg.notice {
            self.results_wait = false;
            if !self.results.is_empty() {
                // Background results ride in front of what the user typed.
                msg.results = std::mem::take(&mut self.results);
                msg.text = format!("{}\n\n{}", notices_message(&msg.results), msg.text);
            }
        }
        // From now on the app is busy, also while it looks at files.
        self.work = Some(Work::new(self.now()));
        self.cancel = tokio_util::sync::CancellationToken::new();
        let flow = Flow {
            ui: self.ui.clone(),
            epoch: self.epoch,
        };
        tokio::spawn(async move {
            if let Some(ok) = flow.go(&msg).await {
                flow.with(move |app| app.after(ok)).await;
            }
        });
    }

    pub fn compact(&mut self, trigger: Trigger, instructions: Option<String>) {
        if self.history.is_empty() {
            self.say(Default::default(), "Chưa có hội thoại để nén.");
            return;
        }
        self.work = Some(Work::compacting(self.now()));
        let flow = Flow {
            ui: self.ui.clone(),
            epoch: self.epoch,
        };
        tokio::spawn(async move {
            if let Some(ok) = flow.compact(trigger, instructions, None, false).await {
                flow.with(move |app| app.after(ok)).await;
            }
        });
    }

    fn stopped_compacting(&mut self) -> bool {
        self.info("Đã dừng nén; hội thoại giữ nguyên.");
        false
    }

    fn compacted(&mut self, trigger: Trigger, result: Compacted) -> bool {
        if result.summary.is_some() || result.pruned > 0 {
            // The clock's reminder was in what is gone, and so was what the provider cached.
            self.context = crate::app::Context {
                tokens: Some(result.after),
                estimated: true,
                floor: None,
                failures: self.context.failures,
                ..Default::default()
            };
            self.clock = None;
            let kind = if trigger == Trigger::Manual {
                CompactTrigger::Manual
            } else {
                CompactTrigger::Auto
            };
            self.record_compact(kind, result.before, result.after, result.messages.clone());
            self.history = result.messages;
            self.push(Item::Compacted {
                summary: result.summary,
                sizes: Some((result.before, result.after)),
                pruned: result.pruned,
            });
        }
        let ok = result.error.is_none();
        if let Some(error) = result.error {
            self.error(format!("Không tóm tắt được hội thoại: {error}"));
            if trigger != Trigger::Manual {
                self.context.failures += 1;
                if self.context.failures >= MAX_AUTO_FAILURES {
                    self.info(format!("Tự nén lỗi {MAX_AUTO_FAILURES} lần liên tiếp nên đã tắt cho phiên này; gõ /compact để thử lại."));
                }
            }
        } else {
            self.context.failures = 0;
        }
        self.context.floor = self
            .limits()
            .filter(|l| result.after >= l.threshold)
            .map(|_| result.after);
        ok || trigger == Trigger::Auto
    }

    /// What waited goes next, one message per turn. After a stop or an error it returns to the box instead, to
    /// be looked at first.
    fn after(&mut self, ok: bool) {
        self.work = None;
        self.live_todos = None;
        self.idle_since = self.now();
        self.results_wait |= !ok;
        if self.leaving {
            return;
        }
        if self.queue.is_empty() {
            self.deliver_results();
        } else if ok && self.amended.is_some() {
            // What is being changed goes once that is done.
        } else if ok {
            let next = self.queue.remove(0);
            self.send(next);
        } else {
            self.take_back_queue();
            self.warn("Tin đang chờ đã được trả về ô nhập");
        }
    }

    /// What is being changed in the box goes back among those that wait.
    fn stow(&mut self) {
        if let Some(at) = self.amended.take()
            && let Some(msg) = self.queue.get_mut(at)
        {
            msg.draft = self.prompt.draft();
            self.prompt.clear();
        }
    }

    /// The waiting messages go into the box, before what is typed there.
    pub fn take_back_queue(&mut self) {
        self.stow();
        let waiting = std::mem::take(&mut self.queue).into_iter().map(|m| m.draft);
        let all = Draft::join(waiting.chain([self.prompt.draft()]));
        self.prompt.set(&all);
    }

    /// A waiting message into the box: the last one first, and with it unchanged the one before.
    pub fn amend(&mut self) -> bool {
        let at = match self.amended {
            None if self.prompt.is_empty() => self.queue.len().checked_sub(1),
            Some(at)
                if self
                    .queue
                    .get(at)
                    .is_some_and(|m| m.draft.sent() == self.prompt.draft().sent()) =>
            {
                at.checked_sub(1)
            }
            _ => None,
        };
        let Some(draft) = at.and_then(|at| self.queue.get(at)).map(|m| m.draft.clone()) else {
            return false;
        };
        self.amended = at;
        self.prompt.set(&draft);
        self.chat.go_to_end();
        true
    }

    /// In its old place, not behind the others.
    pub fn amend_to(&mut self, msg: Outgoing) {
        match self.amended.take().and_then(|at| self.queue.get_mut(at)) {
            Some(old) => {
                *old = msg;
                self.send_waiting();
            }
            None => self.send(msg),
        }
    }

    /// The box is wanted for something else: the message stays as it was, and goes if it is its turn.
    pub fn amend_off(&mut self) {
        if self.amended.take().is_some() {
            self.send_waiting();
        }
    }

    /// The turn may have ended while a message was being changed.
    pub fn send_waiting(&mut self) {
        if !self.is_busy() && self.amended.is_none() && !self.queue.is_empty() {
            let next = self.queue.remove(0);
            self.send(next);
        }
    }

    /// Background results go to the model by themselves when nothing else is going on.
    pub fn deliver_results(&mut self) {
        if self.results.is_empty()
            || self.results_wait
            || self.is_busy()
            || self.is_asked()
            || !self.queue.is_empty()
            || self.leaving
        {
            return;
        }
        let results = std::mem::take(&mut self.results);
        self.send(Outgoing {
            text: notices_message(&results),
            notice: true,
            results,
            ..Outgoing::default()
        });
    }

    /// A message that was not sent: its line leaves the screen, its words return to the box.
    fn give_back(&mut self, msg: Outgoing) {
        if !msg.notice {
            let line = self
                .chat
                .entries()
                .iter()
                .rev()
                .find(|e| matches!(&e.item, Item::User { text, .. } if *text == msg.display))
                .map(|e| e.id);
            self.chat
                .retain(|id, item| Some(id) != line && !(matches!(item, Item::Steps) && Some(id) > line));
        }
        self.return_words(msg);
    }

    /// The words of a message that did not go, before what waits and what is typed.
    fn return_words(&mut self, msg: Outgoing) {
        self.results.splice(0..0, msg.results);
        if !msg.notice {
            self.stow();
            let waiting = std::mem::take(&mut self.queue).into_iter().map(|m| m.draft);
            let draft = if msg.draft.is_blank() {
                Draft::plain(&msg.display)
            } else {
                msg.draft
            };
            let all = Draft::join([draft].into_iter().chain(waiting).chain([self.prompt.draft()]));
            self.prompt.set(&all);
        }
    }

    fn begin(&mut self, msg: &Outgoing, again: bool, waive: Sources) -> (Turn, Option<u64>) {
        let line = (!msg.notice && !again).then(|| {
            self.chat.push(Item::User {
                text: msg.display.clone(),
                files: Vec::new(),
            })
        });
        if !again {
            self.chat.push(Item::Steps);
        }
        if self.work.as_ref().is_none_or(|w| w.compacting) {
            self.work = Some(Work::new(self.now()));
        }
        if self.cancel.is_cancelled() && again {
            self.cancel = tokio_util::sync::CancellationToken::new();
        }
        self.stream = Stream::default();
        let mark = self.mark();
        self.stream.marks = [mark; 3];
        self.config = ot_base::config::Config::load(&self.rt.harness.home);
        let mut turn = self.turn(msg.text.clone());
        turn.images.clone_from(&msg.images);
        turn.cancel = self.cancel.clone();
        turn.waive = waive;
        turn.show_thoughts = self.thinking() != crate::chat::Thinking::Hidden;
        turn.compact_at = self
            .limits()
            .filter(|_| self.compacts_itself())
            .map(|l| l.threshold as u64);
        // A run is allowed by what the user did, never by a background result.
        let desk = msg
            .desk
            .or(self.desk_on.then_some(OptIn::Session))
            .filter(|_| !msg.notice);
        if let Some(opt_in) = desk {
            turn.preload = vec![DESK_RUN.into()];
            turn.desk = Some(reminder(opt_in, self.rt.desk.playbooks()));
            turn.desk_opt_in = Some(opt_in);
        }
        (turn, line)
    }

    // ---- the answer coming in

    fn mark(&self) -> Mark {
        let length = |id: u64| {
            if let Some(Item::Answer { text, .. }) = self.chat.get(id) {
                text.len()
            } else {
                0
            }
        };
        Mark {
            last: self.chat.last_id(),
            answer: self.stream.answer.map(|id| (id, length(id))),
        }
    }

    /// Words come in bursts; on screen they flow. The more wait, the faster.
    pub fn flow_text(&mut self) {
        let waiting = &self.stream.waiting;
        if waiting.is_empty() {
            return;
        }
        let count = (waiting.len() / 5).max(6);
        let at = waiting
            .char_indices()
            .map(|(i, _)| i)
            .find(|i| *i >= count)
            .unwrap_or(waiting.len());
        let rest = self.stream.waiting.split_off(at);
        let text = std::mem::replace(&mut self.stream.waiting, rest);
        self.write(&text);
    }

    fn flush(&mut self) {
        let text = std::mem::take(&mut self.stream.waiting);
        if !text.is_empty() {
            self.write(&text);
        }
    }

    fn write(&mut self, more: &str) {
        if let Some(id) = self.stream.thought {
            self.chat.edit(id, |item| {
                if let Item::Thought { text, .. } = item {
                    *text += more;
                }
            });
            return;
        }
        let id = *self.stream.answer.get_or_insert_with(|| {
            self.chat.push(Item::Answer {
                text: String::new(),
                done: false,
            })
        });
        self.chat.edit(id, |item| {
            if let Item::Answer { text, .. } = item {
                *text += more;
            }
        });
    }

    fn open_thought(&mut self) {
        if self.stream.thought.is_some() {
            return;
        }
        self.flush();
        let now = self.now();
        let last = self.stream.last_thought.filter(|id| *id == self.chat.last_id());
        let id = last.unwrap_or_else(|| {
            self.chat.push(Item::Thought {
                text: String::new(),
                done: false,
                started: Some(now),
                millis: None,
            })
        });
        self.chat.edit(id, |item| {
            if let Item::Thought { text, done, .. } = item {
                *done = false;
                if !text.is_empty() {
                    *text += "\n\n";
                }
            }
        });
        (self.stream.thought, self.stream.last_thought) = (Some(id), Some(id));
    }

    fn close_thought(&mut self) {
        if self.stream.thought.is_none() {
            return;
        }
        self.flush();
        let now = self.now();
        if let Some(id) = self.stream.thought.take() {
            self.chat.edit(id, |item| {
                if let Item::Thought {
                    done,
                    started,
                    millis,
                    ..
                } = item
                {
                    *done = true;
                    *millis = started.map(|s| now - s);
                }
            });
        }
    }

    fn close_answer(&mut self) {
        let rest = self.stream.cards.end();
        self.stream.waiting += &rest;
        self.flush();
        if let Some(id) = self.stream.answer.take() {
            self.chat.edit(id, |item| {
                if let Item::Answer { text, done } = item {
                    // Status lines of the todo list the model repeated leave the screen as they leave history.
                    *text = strip_echoes(text, false);
                    *done = true;
                }
            });
        }
    }

    /// The text of the last requests is not part of the conversation any more.
    fn retract(&mut self, steps: u8) {
        self.stream.waiting.clear();
        (self.stream.thought, self.stream.last_thought) = (None, None);
        self.stream.cards = CardFilter::default();
        let from = self.stream.marks[2usize.saturating_sub(usize::from(steps))];
        if let Some((id, length)) = from.answer {
            self.chat.edit(id, |item| {
                if let Item::Answer { text, .. } = item {
                    text.truncate(length);
                }
            });
        }
        // Only text and reasoning go: a tool line beside a dropped draft stays.
        self.chat.retain(|id, item| {
            id <= from.last || !matches!(item, Item::Answer { .. } | Item::Thought { .. })
        });
        self.stream.answer = from.answer.map(|a| a.0);
        self.stream.marks = [self.mark(); 3];
    }

    fn on_event(&mut self, event: Event, recover: bool) {
        let now = self.now();
        if let Some(work) = &mut self.work {
            work.heard(&event, now);
        }
        match &event {
            Event::ThoughtStart => return self.open_thought(),
            Event::Thought(text) => {
                self.open_thought();
                self.stream.waiting += text;
                return;
            }
            Event::ThoughtEnd => return self.close_thought(),
            Event::Progress => return,
            _ => self.close_thought(),
        }
        if let Event::Text(text) = &event {
            let shown = self.stream.cards.push(text);
            self.stream.waiting += &shown;
            return;
        }
        self.flush();
        match event {
            Event::ToolStart {
                call_id,
                name,
                label,
                input,
                step,
            } => {
                self.close_answer();
                self.stream.desk_started |= name == DESK_RUN;
                if name == TODO_WRITE {
                    self.stream.todos.insert(call_id.clone(), input);
                }
                let title = self.title_of(&name);
                let reads = self.reads(&name);
                self.push(Item::Tool(Call {
                    reads,
                    id: call_id,
                    name,
                    label,
                    title,
                    state: CallState::Running,
                    output: String::new(),
                    source: None,
                    millis: None,
                    decision: None,
                    step: Some(step),
                }));
            }
            Event::ToolEnd {
                call_id,
                ok,
                output,
                chart,
                millis,
            } => {
                let registry = self.rt.registry.clone();
                self.chat.edit_call(&call_id, |call| {
                    let trusted = ok && names_sources(&registry, &call.name);
                    call.state = if ok { CallState::Ok } else { CallState::Failed };
                    call.source = crate::chat::source_of(&output, trusted);
                    (call.output, call.millis) = (output, Some(millis));
                });
                if let Some(chart) = chart.filter(|_| ok) {
                    self.note_chart(&call_id, &chart);
                    self.push_chart(&chart);
                }
                if let Some(todos) = self.stream.todos.get(&call_id).filter(|_| ok).and_then(todos_of) {
                    self.live_todos = Some(todos);
                }
            }
            // How many tools wait to be loaded is for /context, not for the conversation.
            Event::Notice(text) if text.starts_with(ot_core::agent::DEFERRED) => {}
            Event::Notice(text) => self.info(text),
            Event::Retract(steps) => self.retract(steps),
            Event::Card(card) => self.stream.card = Some(card),
            Event::MemoryRedaction { kept, record, held } => {
                if !record.is_empty() {
                    self.history = kept;
                    self.record_redaction(record);
                }
                self.held_notice(held.as_ref());
            }
            Event::Error { message, .. } => {
                self.stream.failed = true;
                let long = is_context_overflow(&message);
                self.error(message);
                if long && recover {
                    self.stream.overflow = true;
                    self.info("Hội thoại quá dài cho model: đang nén rồi thử lại một lần.");
                } else if long {
                    self.info("Hội thoại có thể đã quá dài cho model này: gõ /compact để nén rồi hỏi lại.");
                }
            }
            Event::Step { usage, tools, .. } => {
                self.stream.last_thought = None;
                self.stream.marks = [self.stream.marks[1], self.stream.marks[2], self.mark()];
                if let Some(input) = usage.input.filter(|n| *n > 0) {
                    self.context.tokens = Some((input + usage.output.unwrap_or(0)) as f64);
                    self.context.estimated = false;
                    let request = cache::Request::new(&usage, tools, now, self.context.last.as_ref());
                    self.stream.turn_cache = Some(cache::Turn::with(self.stream.turn_cache, &request));
                    (self.context.turn, self.context.last) = (self.stream.turn_cache, Some(request));
                }
            }
            _ => {}
        }
    }

    /// The turn is over; everything it said came before this.
    fn end(
        &mut self,
        result: Result<Done, TurnError>,
        desk: Option<OptIn>,
        notice: bool,
        stopped: bool,
    ) -> Ended {
        self.close_thought();
        self.close_answer();
        let mut ended = Ended::Ok(false);
        let mut unanswered = false;
        match result {
            Ok(done) => {
                // It overflowed before a tool ran: nothing worth keeping, the message goes again.
                let ran = done.messages.iter().any(|m| m.role == ot_llm::Role::Tool);
                if self.stream.overflow && !stopped {
                    ended = Ended::TooLong { ran };
                }
                if ran || !self.stream.overflow {
                    unanswered = done.unanswered;
                    self.keep(&done);
                }
                if done.outcome == Outcome::Aborted || stopped {
                    self.info("Đã dừng.");
                } else if matches!(ended, Ended::Ok(_)) {
                    ended = Ended::Ok(done.outcome == Outcome::Completed && !self.stream.failed);
                }
            }
            Err(TurnError::Held { .. }) if stopped => {
                self.info("Đã dừng.");
                ended = Ended::Held(None);
            }
            Err(TurnError::Held { hold, message }) => {
                if !notice {
                    self.call_user(Kind::Error, &message);
                }
                let failed = hold.failed();
                let card = (failed.profile || failed.constraints).then(|| (failed, message.clone()));
                if card.is_none() {
                    // Too large for the model: no choice would help, the line says why.
                    self.error(message);
                }
                ended = Ended::Held(card);
            }
            Err(TurnError::Setup(message)) => {
                self.stream.failed = true;
                self.error(message);
            }
        }
        self.chat.stop_calls();
        let failed = self.stream.failed;
        if matches!(ended, Ended::Ok(_)) {
            if let Some(opt_in) =
                desk.filter(|d| *d != OptIn::Session && !self.stream.desk_started && !failed && !stopped)
            {
                self.info(skipped_note(opt_in, self.rt.desk.playbooks()));
            }
            if !stopped && !notice {
                let last = self.chat.entries().iter().rev().find_map(|e| match &e.item {
                    Item::Answer { text, .. } | Item::Error(text) => Some(one_line(text)),
                    _ => None,
                });
                let text = last
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "Đã trả lời xong".into());
                if failed {
                    self.call_user(Kind::Error, &format!("Lỗi: {text}"));
                } else {
                    self.call_user(Kind::Done, &text);
                }
            }
        }
        let worked = self.work.as_ref().map_or(0, |w| w.worked(self.now()));
        if matches!(ended, Ended::Ok(true)) && (worked >= DONE_LINE || unanswered) {
            let background = self
                .agents
                .values()
                .filter(|a| a.background && a.status.is_active())
                .count();
            self.push(Item::Done {
                millis: worked,
                background,
                unanswered,
            });
        }
        self.live_todos = None;
        self.watch_scratch();
        ended
    }

    /// What a server calls its tool, when that is more than the tool's name.
    /// Whether a tool only reads, by its own word.
    pub fn reads(&self, name: &str) -> Option<bool> {
        Some(self.rt.registry.get(name)?.read_only)
    }

    pub fn title_of(&self, name: &str) -> Option<String> {
        let shown = self.rt.registry.get(name)?.display_name.clone()?;
        let title = shown.split_once(" · ").map(|(_, title)| title.to_owned())?;
        (!name.ends_with(&title)).then_some(title)
    }

    fn keep(&mut self, done: &Done) {
        self.context.tokens = Some(done.context_tokens as f64);
        self.context.estimated = done.estimated;
        self.clock = done.clock.clone().or(self.clock.take());
        let card = self.stream.card.take();
        let made = card
            .filter(|_| !done.messages.is_empty())
            .and_then(|draft| self.take_card(&draft));
        if !done.messages.is_empty() {
            self.history.extend(done.messages.iter().cloned());
            self.record_turn(done);
        }
        if !done.data_gaps.is_empty() {
            self.info(ot_core::turn::failures::gaps_line(&done.data_gaps));
        }
        if let Some((id, draft)) = made {
            self.show_card(id, draft);
        }
    }

    /// Says when the temp folder grew past a step.
    fn watch_scratch(&self) {
        let Some(pad) = self.rt.workspace.scratch.clone().filter(|p| p.usable()) else {
            return;
        };
        let limit = self
            .config
            .number("scratchpad.warnMB")
            .map_or(ot_core::fs::scratch::WARN_MB, |n| n as u64)
            * 1024
            * 1024;
        let (ui, warning) = (self.ui.clone(), self.scratch.clone());
        tokio::task::spawn_blocking(move || {
            let usage = pad.usage();
            let text = warning
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(&pad, &usage, limit);
            if let Some(text) = text {
                ui.tell(move |app| app.push(Item::Warning(text)));
            }
        });
    }

    /// The user has been away: a big conversation is summarized now, so that the next message does not send
    /// all of it again to a provider that no longer has it cached.
    pub fn compact_when_idle(&mut self) {
        let (minutes, tokens) = idle_compact_settings(&self.config);
        if self.idle_spent
            || self.is_busy()
            || self.history.is_empty()
            || !self.compacts_itself()
            || minutes <= 0.0
        {
            return;
        }
        if ((self.now() - self.idle_since) as f64) < minutes * 60_000.0 {
            return;
        }
        let working = self.agents.values().any(|a| a.status.is_active());
        if self.pane.is_some()
            || self.is_asked()
            || working
            || !self.results.is_empty()
            || self.context.failures >= MAX_AUTO_FAILURES
        {
            // Not now: after another spell.
            self.idle_since = self.now();
            return;
        }
        self.idle_spent = true;
        if self
            .context
            .tokens
            .unwrap_or_else(|| tokens_of(&self.history) as f64)
            >= tokens
        {
            self.compact(Trigger::Idle, None);
        }
    }

    /// Esc.
    pub fn stop(&mut self) {
        self.cancel.cancel();
    }
}
