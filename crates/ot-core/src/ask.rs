//! Questions from the model to the user (the `ask_user` tool): a few multiple-choice questions, answered in a
//! prompt that takes the input's place. One request is shown at a time, stopping the turn cancels what
//! waits, and with no UI attached the model is told to ask in plain text instead.

use indexmap::IndexMap;
use ot_base::js;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskQuestion {
    /// Short chip label, e.g. "Khung thời gian".
    pub header: String,
    pub question: String,
    pub options: Vec<AskOption>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AskRequest {
    pub id: u64,
    /// The tool call this belongs to, so the transcript can show "waiting for you".
    pub call_id: String,
    pub questions: Vec<AskQuestion>,
}

/// Question text → answer.
pub type Answers = IndexMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskResult {
    Answered(Answers),
    Declined,
    Cancelled,
    /// Nobody to ask.
    Headless,
}

type OnChange = Arc<dyn Fn(Option<AskRequest>) + Send + Sync>;
type OnAnswered = Arc<dyn Fn(&[AskQuestion], &Answers) + Send + Sync>;

#[derive(Default)]
struct State {
    queue: VecDeque<(AskRequest, oneshot::Sender<AskResult>)>,
    next: u64,
    on_change: Option<OnChange>,
    on_answered: Option<OnAnswered>,
}

#[derive(Default)]
pub struct AskBroker {
    state: Mutex<State>,
    interactive: AtomicBool,
}

impl AskBroker {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A UI answers questions from now on; it hears the request to show, or none.
    pub fn attach(&self, on_change: impl Fn(Option<AskRequest>) + Send + Sync + 'static) {
        self.state().on_change = Some(Arc::new(on_change));
        self.interactive.store(true, Ordering::Relaxed);
    }

    /// The user's answers as they come (the auto-mode classifier counts them as the user's words).
    pub fn on_answered(&self, listener: impl Fn(&[AskQuestion], &Answers) + Send + Sync + 'static) {
        self.state().on_answered = Some(Arc::new(listener));
    }

    pub fn head(&self) -> Option<AskRequest> {
        self.state().queue.front().map(|(request, _)| request.clone())
    }

    fn changed(&self) {
        let listener = self.state().on_change.clone();
        if let Some(listener) = listener {
            listener(self.head());
        }
    }

    pub async fn ask(
        &self,
        questions: Vec<AskQuestion>,
        cancel: &CancellationToken,
        call_id: &str,
    ) -> AskResult {
        if !self.interactive.load(Ordering::Relaxed) {
            return AskResult::Headless;
        }
        let (send, answer) = oneshot::channel();
        let id = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            state.queue.push_back((
                AskRequest {
                    id,
                    call_id: call_id.into(),
                    questions,
                },
                send,
            ));
            id
        };
        // Leaves the queue however the wait ends, also when the turn's task is dropped.
        let _waiting = Waiting { broker: self, id };
        self.changed();
        tokio::select! {
            biased;
            () = cancel.cancelled() => AskResult::Cancelled,
            answer = answer => answer.unwrap_or(AskResult::Cancelled),
        }
    }

    /// The user's answers, or none when they declined.
    pub fn respond(&self, id: u64, answers: Option<Answers>) {
        let (entry, listener) = {
            let mut state = self.state();
            let at = state.queue.iter().position(|(request, _)| request.id == id);
            (
                at.and_then(|at| state.queue.remove(at)),
                state.on_answered.clone(),
            )
        };
        let Some((request, send)) = entry else { return };
        if let (Some(answers), Some(listener)) = (&answers, listener) {
            listener(&request.questions, answers);
        }
        let _ = send.send(answers.map_or(AskResult::Declined, AskResult::Answered));
        self.changed();
    }
}

struct Waiting<'a> {
    broker: &'a AskBroker,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let left = {
            let mut state = self.broker.state();
            let before = state.queue.len();
            state.queue.retain(|(request, _)| request.id != self.id);
            state.queue.len() != before
        };
        if left {
            self.broker.changed();
        }
    }
}

impl AskResult {
    /// What the model reads back.
    pub fn text(&self) -> String {
        match self {
            Self::Answered(answers) => {
                // JSON strings, so a typed answer containing " cannot break the format.
                let quoted = |text: &String| js::stringify(&text.as_str().into());
                let pairs: Vec<String> =
                    answers.iter().map(|(q, a)| format!("{}={}", quoted(q), quoted(a))).collect();
                format!("The user answered: {}. Carry on based on these answers.", pairs.join(", "))
            }
            Self::Headless => "There is no interface to ask the user with choices. Ask one short question in your answer, then stop.".into(),
            Self::Cancelled => "The question was cancelled.".into(),
            Self::Declined => "The user skipped the questions. Pick the most reasonable option yourself, state the assumption at the start of the answer and carry on; if you really cannot continue without an answer, say what information you need and stop.".into(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/ask", "formatAskResult", |a| {
            let result = match a[0]["reason"].as_str() {
                Some("headless") => AskResult::Headless,
                Some("cancelled") => AskResult::Cancelled,
                Some(_) => AskResult::Declined,
                None => AskResult::Answered(serde_json::from_value(a[0]["answers"].clone()).unwrap()),
            };
            result.text().into()
        });
    }

    fn one(question: &str) -> Vec<AskQuestion> {
        vec![AskQuestion {
            header: "h".into(),
            question: question.into(),
            options: Vec::new(),
            multi_select: false,
        }]
    }

    #[tokio::test]
    async fn one_question_at_a_time() {
        let broker = Arc::new(AskBroker::default());
        let cancel = CancellationToken::new();
        assert_eq!(broker.ask(one("a"), &cancel, "c").await, AskResult::Headless);
        let (send, mut shown) = tokio::sync::mpsc::unbounded_channel();
        broker.attach(move |head| {
            let _ = send.send(head.map(|r| (r.id, r.questions[0].question.clone())));
        });
        let ask = |text: &'static str| {
            let (broker, cancel) = (broker.clone(), cancel.clone());
            tokio::spawn(async move { broker.ask(one(text), &cancel, "c").await })
        };
        let first = ask("a");
        assert_eq!(shown.recv().await.unwrap(), Some((1, "a".into())));
        let second = ask("b");
        assert_eq!(shown.recv().await.unwrap(), Some((1, "a".into())));
        let answers = Answers::from_iter([("a".to_owned(), "x".to_owned())]);
        broker.respond(1, Some(answers.clone()));
        assert_eq!(first.await.unwrap(), AskResult::Answered(answers));
        assert_eq!(shown.recv().await.unwrap(), Some((2, "b".into())));
        cancel.cancel();
        assert_eq!(second.await.unwrap(), AskResult::Cancelled);
        assert_eq!((shown.recv().await.unwrap(), broker.head()), (None, None));
    }
}
