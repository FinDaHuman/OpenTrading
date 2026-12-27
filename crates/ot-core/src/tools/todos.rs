//! The model's task list, read back from history alone, so it survives `--resume` and empties with /new.

use crate::compact_marker::{compact_carry, is_compact_marker};
use crate::messages::{calls, results};
use ot_base::js;
use ot_llm::message::{Message, Role};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

pub const TODO_WRITE: &str = "todo_write";
/// First words of every successful result; the UI keys its one-line summary on it. The result reads as an
/// instruction, not as prose an answer could reuse: an older wording was copied into answers, then became
/// a whole answer.
pub const TODO_PREFIX: &str = "[todo_write] Saved";
/// Earlier prefixes, still in saved sessions.
pub const VI_TODO_PREFIX: &str = "[todo_write] Đã lưu";
pub const LEGACY_TODO_PREFIX: &str = "Đã cập nhật việc cần làm";
/// Harness marks on a message: a provider ignores a namespace it does not own, so the model never sees it.
pub const HARNESS_OPTIONS: &str = "opentrading";
pub const MAX_TODOS: usize = 20;
const MAX_CONTENT_CHARS: usize = 200;

/// A list the model has not touched for this many user turns belongs to an earlier question: it is no
/// longer recited or pinned, so it cannot pull a new question back to old work.
const STALE_TURNS: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

impl TodoStatus {
    pub fn mark(self) -> &'static str {
        match self {
            Self::Completed => "[x]",
            Self::InProgress => "[>]",
            Self::Pending => "[ ]",
            Self::Cancelled => "[-]",
        }
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::Pending | Self::InProgress)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Todo {
    pub content: String,
    pub status: TodoStatus,
}

/// The list in `todos`, when every item is valid.
fn parse(todos: Option<&Value>) -> Option<Vec<Todo>> {
    let mut list = Vec::<Todo>::deserialize(todos?).ok()?;
    for todo in &mut list {
        todo.content = todo.content.trim().to_owned();
    }
    let fits = |t: &Todo| (1..=MAX_CONTENT_CHARS).contains(&js::len(&t.content));
    list.iter().all(fits).then_some(list)
}

/// The list a `todo_write` call holds.
pub fn todos_of(input: &Value) -> Option<Vec<Todo>> {
    parse(input.get("todos")).filter(|list| list.len() <= MAX_TODOS)
}

/// Rules the schema cannot express; each message tells the model how to fix the call.
pub fn todo_problems(todos: &[Todo]) -> Vec<String> {
    let mut problems = Vec::new();
    let running = todos
        .iter()
        .filter(|t| t.status == TodoStatus::InProgress)
        .count();
    if running > 1 {
        problems.push(format!(
            "{running} tasks are in_progress; keep one in progress and the others pending."
        ));
    }
    let mut seen = HashSet::new();
    for todo in todos {
        if !seen.insert(todo.content.trim().to_lowercase()) {
            problems.push(format!(
                "Duplicate task: \"{}\". List each task once.",
                todo.content
            ));
        }
    }
    problems
}

fn render(todos: &[Todo], between: &str) -> String {
    todos
        .iter()
        .map(|t| format!("{} {}", t.status.mark(), t.content))
        .collect::<Vec<_>>()
        .join(between)
}

pub fn render_todos(todos: &[Todo]) -> String {
    render(todos, "\n")
}

/// Done, and the items still in scope (cancelled ones do not count).
pub fn todo_progress(todos: &[Todo]) -> (usize, usize) {
    let count = |f: fn(TodoStatus) -> bool| todos.iter().filter(|t| f(t.status)).count();
    (
        count(|s| s == TodoStatus::Completed),
        count(|s| s != TodoStatus::Cancelled),
    )
}

pub fn has_open_todos(todos: &[Todo]) -> bool {
    todos.iter().any(|t| t.status.is_open())
}

/// The todo list as of the last successful `todo_write` in history, or empty once it is stale.
pub fn current_todos<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<Todo> {
    let mut inputs: HashMap<&str, &Value> = HashMap::new();
    let mut current = Vec::new();
    let mut turns = 0;
    for message in messages {
        if message.role == Role::User {
            turns += 1;
        }
        if message.role == Role::Assistant && harness_marks(message).contains_key("retiredTodos") {
            current.clear();
        }
        // The list in force when the history was compacted (its calls were summarized).
        if is_compact_marker(message)
            && let Some(carried) = parse(compact_carry(message).todos.as_ref())
        {
            current = carried;
            turns = 0;
        }
        for call in calls(message).filter(|c| c.tool_name == TODO_WRITE) {
            inputs.insert(&call.tool_call_id, &call.input);
        }
        for result in results(message).filter(|r| r.tool_name == TODO_WRITE) {
            let failed = result.output.as_ref().is_some_and(|o| o.is_error());
            let list = inputs
                .get(result.tool_call_id.as_str())
                .and_then(|input| todos_of(input));
            if let (false, Some(list)) = (failed, list) {
                current = list;
                turns = 0;
            }
        }
    }
    if turns >= STALE_TURNS { Vec::new() } else { current }
}

/// The harness's own marks on a message (never sent to a model).
pub fn harness_marks(message: &Message) -> Map<String, Value> {
    let marks = message
        .provider_options
        .as_ref()
        .and_then(|o| o.get(HARNESS_OPTIONS));
    marks.and_then(Value::as_object).cloned().unwrap_or_default()
}

/// Whether this turn's messages hold a successful `todo_write` (the model touched its list).
pub fn touched_todos(messages: &[Message]) -> bool {
    messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .flat_map(results)
        .any(|r| r.tool_name == TODO_WRITE && !r.output.as_ref().is_some_and(|o| o.is_error()))
}

/// The turn's messages with the list retired when the model answered but left items open in a list it
/// touched this turn, and what it left. The harness never marks an item done for the model: the items are
/// recorded as unconfirmed, as they were. Untouched lists of earlier turns are left alone.
pub fn retire_left_todos(history: &[Message], turn: Vec<Message>) -> (Vec<Message>, Vec<Todo>) {
    if !touched_todos(&turn) {
        return (turn, Vec::new());
    }
    let mut left = current_todos(history.iter().chain(&turn));
    left.retain(|t| t.status.is_open());
    let mut turn = turn;
    let last = turn.iter_mut().rfind(|m| m.role == Role::Assistant);
    let Some(last) = last.filter(|_| !left.is_empty()) else {
        return (turn, Vec::new());
    };
    let options = last.provider_options.get_or_insert_default();
    options.insert(HARNESS_OPTIONS.into(), json!({ "retiredTodos": left }));
    (turn, left)
}

/// What the user is told about a retired list.
pub fn retired_note(left: &[Todo]) -> String {
    let (count, items) = (left.len(), render(left, "; "));
    format!(
        "Model trả lời nhưng chưa đóng {count} việc trong danh sách: {items}. Đã gỡ danh sách; các việc này CHƯA được xác nhận là xong."
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/tools/todos";
        let messages = |v: &Value| serde_json::from_value::<Vec<Message>>(v.clone()).unwrap();
        let todos = |v: &Value| serde_json::from_value::<Vec<Todo>>(v.clone()).unwrap();
        check_plain(module, "currentTodos", |a| json!(current_todos(&messages(&a[0]))));
        check_plain(module, "harnessMarks", |a| {
            harness_marks(&serde_json::from_value(a[0].clone()).unwrap()).into()
        });
        check_plain(module, "hasOpenTodos", |a| has_open_todos(&todos(&a[0])).into());
        check_plain(module, "renderTodos", |a| render_todos(&todos(&a[0])).into());
        check_plain(module, "retiredNote", |a| retired_note(&todos(&a[0])).into());
        check_plain(module, "todoProblems", |a| json!(todo_problems(&todos(&a[0]))));
        check_plain(module, "touchedTodos", |a| touched_todos(&messages(&a[0])).into());
        check_plain(module, "todoProgress", |a| {
            let (done, total) = todo_progress(&todos(&a[0]));
            json!({ "done": done, "total": total })
        });
        check_plain(module, "retireLeftTodos", |a| {
            let (messages, left) = retire_left_todos(&messages(&a[0]), messages(&a[1]));
            json!({ "messages": messages, "left": left })
        });
    }
}
