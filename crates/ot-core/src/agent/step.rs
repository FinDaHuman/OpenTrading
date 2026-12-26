//! One model request of a turn: streams the reply and runs the tools it calls, all at once as they arrive.

use super::call::{self, Offer};
use super::event::{Emit, ErrorKind, Event};
use super::prepare::Prepared;
use crate::chat::describe_error;
use crate::memory::cards::CardFilter;
use crate::tools::ToolRegistry;
use crate::tools::def::{Caller, Reply, ToolContext, ToolDef};
use crate::tools::errors::tool_error_text;
use crate::tools::label::label;
use crate::tools::loop_guard::LoopGuard;
use crate::tools::registry::model_output;
use crate::tools::run::run_tool;
use crate::turn::markup::MarkupFilter;
use futures::StreamExt;
use indexmap::IndexSet;
use ot_base::js;
use ot_llm::message::{Message, Options, Part, Role, TextPart, ToolCall, ToolOutput, ToolResult};
use ot_llm::request::{Event as Stream, Usage};
use ot_llm::retry::{self, FailureKind, RetryOptions};
use ot_llm::{EventStream, ModelError, ToolChoice};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// No stream part at all for this long: the request is stalled, not slow. Parts are counted after parsing,
/// so a provider's keep-alives do not count.
const STALL: Duration = Duration::from_secs(300);

/// `OPENTRADING_STALL_MS` when it is a positive number (tests), else [`STALL`].
pub fn stall_window() -> Duration {
    let ms = std::env::var("OPENTRADING_STALL_MS")
        .ok()
        .and_then(|ms| ms.trim().parse::<f64>().ok());
    let window = ms
        .filter(|ms| *ms > 0.0)
        .and_then(|ms| Duration::try_from_secs_f64(ms / 1000.0).ok());
    window.unwrap_or(STALL)
}

#[derive(Clone, Debug)]
pub enum Failure {
    Model(ModelError),
    Stall(Duration),
    ToolChoice(String),
    /// Called tools in a step that offers none, and wrote nothing.
    ToolsOff,
}

impl Failure {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Model(error) => ErrorKind::Model(retry::classify(error).kind),
            Self::Stall(_) => ErrorKind::Stall,
            Self::ToolChoice(_) | Self::ToolsOff => ErrorKind::ToolChoice,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Model(error) => describe_error(error),
            Self::Stall(window) => format!(
                "Model không gửi dữ liệu trong {}s (provider hoặc mạng treo); đã dừng lượt để báo lỗi thay vì treo. Gửi lại tin nhắn hoặc đổi model.",
                window.as_secs_f64().round()
            ),
            Self::ToolChoice(tool) => format!("Model không gọi tool {tool} như yêu cầu."),
            Self::ToolsOff => "Model vẫn gọi tool ở bước đã tắt tool, nên lượt dừng khi chưa có câu trả lời. Các lời gọi đó không chạy. Hỏi lại, hoặc đổi model.".into(),
        }
    }

    pub fn is_dropped_connection(&self) -> bool {
        self.kind() == ErrorKind::Model(FailureKind::Network)
    }
}

/// What the step sends.
pub struct StepRequest<'a> {
    pub prepared: &'a Prepared,
    pub registry: &'a Arc<ToolRegistry>,
    pub messages: Vec<Message>,
    pub active: Vec<String>,
    pub loaded: Vec<String>,
    pub choice: Option<ToolChoice>,
    /// 1-based, over the turn.
    pub number: u32,
    pub repeats: Arc<Mutex<LoopGuard>>,
    pub cancel: &'a CancellationToken,
    pub caller: Arc<Caller>,
    pub stall: Duration,
    pub retry: RetryOptions,
    /// Harness markup leaves the text shown.
    pub clean: bool,
    pub emit: &'a Emit,
}

/// How the step ended.
#[derive(Debug, Default)]
pub struct Step {
    /// The assistant's message and its tool results, in call order; empty when the model wrote nothing.
    pub messages: Vec<Message>,
    pub text: String,
    pub tools: Vec<String>,
    /// Calls came although tools are off: none of them ran.
    pub refused: bool,
    pub finish: Option<ot_llm::FinishReason>,
    /// As the provider said it (STOP, UNEXPECTED_TOOL_CALL…).
    pub raw_finish: Option<String>,
    /// The provider's note on that end (Gemini's finishMessage).
    pub finish_message: Option<String>,
    pub reasoned: bool,
    pub usage: Usage,
    /// Markup taken out of the streamed text.
    pub tags: IndexSet<String>,
    /// The provider accepted the request.
    pub started: bool,
    pub aborted: bool,
    pub failure: Option<Failure>,
}

/// When the request counts as stalled; a retry's wait pushes it back.
#[derive(Clone)]
struct Deadline(Arc<Mutex<Instant>>, Duration);

impl Deadline {
    fn push(&self, extra: Duration) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now() + self.1 + extra;
    }

    async fn passed(&self) {
        loop {
            let at = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if at <= Instant::now() {
                return;
            }
            tokio::time::sleep_until(at).await;
        }
    }
}

struct Call {
    id: String,
    name: String,
    output: Option<ToolOutput>,
}

struct Running<'a> {
    request: &'a StepRequest<'a>,
    /// The step's parts in order; a reasoning or text part grows while it is open.
    parts: Vec<Part>,
    /// Which part a stream id writes to.
    open: Vec<(String, usize)>,
    calls: Vec<Call>,
    tasks: JoinSet<(usize, Duration, Result<Reply, String>)>,
    markup: MarkupFilter,
    cards: CardFilter,
    messages: Arc<Vec<Message>>,
    out: Step,
}

pub async fn run(request: StepRequest<'_>) -> Step {
    let deadline = Deadline(
        Arc::new(Mutex::new(Instant::now() + request.stall)),
        request.stall,
    );
    let retry = {
        let (deadline, emit) = (deadline.clone(), request.emit.clone());
        RetryOptions {
            // A deliberate wait is not a stall: the next attempt gets a full window after it.
            on_retry: Some(Arc::new(move |notice| {
                deadline.push(Duration::try_from_secs_f64(notice.delay_ms / 1000.0).unwrap_or_default());
                emit(Event::Retry(notice));
            })),
            ..request.retry.clone()
        }
    };
    let body = request
        .prepared
        .request(&request.messages, &request.active, request.choice.clone());
    let opened = tokio::select! {
        opened = request.prepared.model.stream(&body, request.cancel, &retry) => opened.map_err(Failure::Model),
        () = deadline.passed() => Err(Failure::Stall(request.stall)),
    };
    let mut running = Running {
        messages: Arc::new(request.messages.clone()),
        request: &request,
        parts: Vec::new(),
        open: Vec::new(),
        calls: Vec::new(),
        tasks: JoinSet::new(),
        markup: MarkupFilter::default(),
        cards: CardFilter::default(),
        out: Step::default(),
    };
    match opened {
        Ok(stream) => {
            running.out.started = true;
            running.relay(stream, &deadline).await;
        }
        Err(failure) => running.out.failure = Some(failure),
    }
    running.finish()
}

impl Running<'_> {
    async fn relay(&mut self, stream: EventStream, deadline: &Deadline) {
        let mut served_by = stream.served_by.clone();
        let mut stream = Some(stream);
        deadline.push(Duration::ZERO);
        // A request is alive while parts arrive or while a tool call it made still runs: a subagent or a
        // question to the user can take minutes.
        while stream.is_some() || !self.tasks.is_empty() {
            let next = async {
                match &mut stream {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                () = self.request.cancel.cancelled() => {
                    self.out.aborted = true;
                    return;
                }
                Some(done) = self.tasks.join_next() => {
                    if let Ok((call, took, result)) = done {
                        self.ended(call, took, result);
                    }
                    deadline.push(Duration::ZERO);
                }
                event = next => {
                    deadline.push(Duration::ZERO);
                    match event {
                        Some(Ok(event)) => self.event(event, &mut served_by),
                        Some(Err(error)) => {
                            self.out.failure = Some(Failure::Model(error));
                            stream = None;
                        }
                        None => stream = None,
                    }
                }
                () = deadline.passed(), if self.tasks.is_empty() => {
                    self.out.failure = Some(Failure::Stall(self.request.stall));
                    return;
                }
            }
        }
    }

    fn emit(&self, event: Event) {
        (self.request.emit)(event);
    }

    /// The text or reasoning part that `id` writes to, opened on its first word.
    fn part(&mut self, id: &str, reasoning: bool) -> &mut TextPart {
        let known = self.open.iter().rfind(|(open, _)| open == id).map(|(_, at)| *at);
        let is_same = |at: &usize| matches!(&self.parts[*at], Part::Reasoning(_)) == reasoning;
        let at = known.filter(is_same).unwrap_or_else(|| {
            let part = TextPart::default();
            self.parts.push(if reasoning {
                Part::Reasoning(part)
            } else {
                Part::Text(part)
            });
            self.open.push((id.to_owned(), self.parts.len() - 1));
            self.parts.len() - 1
        });
        match &mut self.parts[at] {
            Part::Text(part) | Part::Reasoning(part) => part,
            _ => unreachable!("only text parts are open"),
        }
    }

    fn close(&mut self, id: &str, reasoning: bool, meta: Options) {
        let known = self.open.iter().any(|(open, _)| open == id);
        if known || !meta.is_empty() {
            let part = self.part(id, reasoning);
            part.provider_options = (!meta.is_empty())
                .then_some(meta)
                .or(part.provider_options.take());
        }
        self.open.retain(|(open, _)| open != id);
    }

    fn event(&mut self, event: Stream, served_by: &mut Option<String>) {
        match event {
            Stream::ReasoningStart { id } => {
                self.part(&id, true);
                self.emit(Event::ThoughtStart);
            }
            Stream::ReasoningDelta { id, text } => {
                self.out.reasoned = true;
                self.part(&id, true).text.push_str(&text);
                self.emit(if text.is_empty() {
                    Event::Progress
                } else {
                    Event::Thought(text)
                });
            }
            Stream::ReasoningEnd { id, meta } => {
                self.close(&id, true, meta);
                self.emit(Event::ThoughtEnd);
            }
            Stream::TextStart { id } => {
                self.part(&id, false);
            }
            Stream::TextDelta { id, text } => {
                self.part(&id, false).text.push_str(&text);
                self.out.text.push_str(&text);
                let shown = if self.request.clean {
                    self.markup.push(&text)
                } else {
                    text
                };
                let shown = self.cards.push(&shown);
                self.show(shown);
            }
            Stream::TextEnd { id, meta } => self.close(&id, false, meta),
            Stream::ToolInputStart { .. } | Stream::ToolInputDelta { .. } => self.emit(Event::Progress),
            Stream::ToolInputEnd { .. } | Stream::Source { .. } => {}
            Stream::ToolCall {
                id,
                name,
                input,
                meta,
            } => self.call(id, &name, &input, meta),
            Stream::Finish(finish) => {
                let said = |vendor: &str, key: &str| {
                    let text = finish.meta.get(vendor)?.get(key)?.as_str()?.trim();
                    (!text.is_empty()).then(|| js::head(text, 300).to_owned())
                };
                self.out.finish = Some(finish.reason);
                self.out.raw_finish = finish.raw_reason.clone();
                self.out.finish_message = said("google", "finishMessage");
                self.out.usage = finish.usage.clone();
                if served_by.is_none() {
                    *served_by = said("openrouter", "provider");
                }
                self.flush();
                self.emit(Event::Step {
                    served_by: served_by.clone(),
                    usage: finish.usage,
                    tools: self.request.active.clone(),
                });
            }
        }
    }

    fn show(&self, text: String) {
        if !text.is_empty() {
            self.emit(Event::Text(text));
        }
    }

    /// Lets go of what the filters held back in case it was the start of a tag.
    fn flush(&mut self) {
        let rest = if self.request.clean {
            self.markup.end()
        } else {
            String::new()
        };
        let rest = self.cards.push(&rest) + &self.cards.end();
        self.show(rest);
    }

    fn call(&mut self, id: String, name: &str, input: &str, meta: Options) {
        // Some models and gateways ignore the choice: a call must not run then, nor keep the turn going.
        if self.request.choice == Some(ToolChoice::None) {
            self.out.refused = true;
            return;
        }
        // Results are matched by id: one a provider left out or used twice gets its own.
        let id = if id.is_empty() || self.calls.iter().any(|c| c.id == id) {
            format!("call_{}", ot_base::unique_id())
        } else {
            id
        };
        let request = self.request;
        let offer = Offer {
            registry: request.registry,
            built: request.prepared.built.as_ref(),
            active: &request.active,
            loaded: &request.loaded,
            messages: &self.messages,
        };
        let found = call::resolve(&offer, name, input);
        self.emit(Event::ToolStart {
            call_id: id.clone(),
            name: found.name.clone(),
            label: label(request.registry, &found.name, &found.input),
            input: found.input.clone(),
            step: request.number,
        });
        self.parts.push(Part::ToolCall(ToolCall {
            tool_call_id: id.clone(),
            tool_name: found.name.clone(),
            // Providers take an object only.
            input: if found.input.is_object() {
                found.input.clone()
            } else {
                Value::Object(Default::default())
            },
            provider_options: (!meta.is_empty()).then_some(meta),
            ..ToolCall::default()
        }));
        self.calls.push(Call {
            id: id.clone(),
            name: found.name,
            output: None,
        });
        let index = self.calls.len() - 1;
        match found.run {
            Err(error) => self.ended(index, Duration::ZERO, Err(error)),
            Ok(def) => self.start(index, id, def, found.input),
        }
    }

    fn start(&mut self, index: usize, call_id: String, def: Arc<ToolDef>, input: Value) {
        let registry = self.request.registry.clone();
        let ctx = ToolContext {
            cancel: self.request.cancel.child_token(),
            agent: registry.origin.clone(),
            repeats: Some(self.request.repeats.clone()),
            messages: self.messages.clone(),
            caller: self.request.caller.clone(),
            ..ToolContext::new(&call_id)
        };
        self.tasks.spawn(async move {
            let from = Instant::now();
            // Its own task, so that a tool that panics is one failed call, not a lost turn.
            let run = tokio::spawn(async move { run_tool(&registry, &def, input, ctx).await });
            let run = AbortOnDrop(run);
            let result = run.await.unwrap_or_else(|e| Err(format!("Tool crashed: {e}")));
            (index, from.elapsed(), result)
        });
    }

    fn ended(&mut self, index: usize, took: Duration, result: Result<Reply, String>) {
        let result = result.map_err(|error| tool_error_text(&error));
        let (ok, output, chart) = match &result {
            Ok(reply) if reply.images.is_empty() => (true, reply.output.clone(), reply.chart.clone()),
            Ok(reply) => (
                true,
                format!("{}\n[{} images]", reply.output, reply.images.len()),
                reply.chart.clone(),
            ),
            Err(error) => (false, error.clone(), None),
        };
        let images = self.request.prepared.images;
        let call = &mut self.calls[index];
        call.output = Some(result.map_or_else(ToolOutput::error, |reply| model_output(&reply, images)));
        let call_id = call.id.clone();
        self.emit(Event::ToolEnd {
            call_id,
            ok,
            output,
            chart,
            millis: took.as_millis() as u64,
        });
    }

    fn finish(mut self) -> Step {
        let cut = self.out.aborted || self.out.failure.is_some();
        if cut {
            // Whole thoughts only: one without its signature is refused when sent back.
            let open: HashSet<usize> = self.open.iter().map(|(_, at)| *at).collect();
            let mut at = 0..;
            self.parts.retain(|part| {
                let open = at.next().is_some_and(|at| open.contains(&at));
                !(open && matches!(part, Part::Reasoning(_)))
            });
        }
        self.parts.retain(|part| match part {
            Part::Text(p) | Part::Reasoning(p) => !p.text.is_empty() || p.provider_options.is_some(),
            _ => true,
        });
        // A cut step of thoughts alone is nothing to keep.
        if cut && self.parts.iter().all(|p| matches!(p, Part::Reasoning(_))) {
            self.parts.clear();
        }
        let mut out = self.out;
        out.tags = std::mem::take(&mut self.markup.tags);
        out.tools = self.calls.iter().map(|c| c.name.clone()).collect();
        if !self.parts.is_empty() {
            out.messages.push(Message::parts(Role::Assistant, self.parts));
        }
        let results: Vec<Part> = self
            .calls
            .into_iter()
            .filter_map(|c| {
                Some(Part::ToolResult(ToolResult {
                    tool_call_id: c.id,
                    tool_name: c.name,
                    output: Some(c.output?),
                    ..ToolResult::default()
                }))
            })
            .collect();
        if !results.is_empty() {
            out.messages.push(Message::parts(Role::Tool, results));
        }
        out
    }
}

/// A task that stops when nobody waits for it any more.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T> Future for AbortOnDrop<T> {
    type Output = Result<T, tokio::task::JoinError>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.0).poll(cx)
    }
}
