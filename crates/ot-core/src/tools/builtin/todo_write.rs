use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::todos::{TODO_PREFIX, TODO_WRITE, TodoStatus, todo_problems, todo_progress, todos_of};
use async_trait::async_trait;
use serde_json::Value;

/// The model's checklist for a multi-step analysis, sent whole each time. The UI pins the open items, and
/// every turn's reminder recites them, so a weak model keeps its goal in view.
struct TodoWrite;

pub fn todo_write() -> ToolDef {
    let description = [
        "Writes the task list for the question being answered; the interface pins it so the user sees progress.",
        "Use when: you expect 3 or more tool rounds, or the user gives a list of tasks. Do not use when: 1–2 tool rounds will do.",
        "Each task is a stage (one round of parallel tool calls), not one per ticker. Send the whole list every time, updating it in the same round as the next step's tools; only one task in_progress.",
        "Mark completed ONLY when the task is really done (missing data or a failed tool keeps it in_progress; dropped means cancelled). The final answer step closes the list in the same step.",
    ];
    let def = ToolDef::new(
        TODO_WRITE,
        description.join(" "),
        tool_schema!("todo_write"),
        TodoWrite,
    );
    ToolDef {
        never_asks: true,
        ..def
    }
}

#[async_trait]
impl Tool for TodoWrite {
    fn summarize(&self, input: &Value) -> Option<String> {
        let (done, total) = todo_progress(&todos_of(input)?);
        Some(format!("Cập nhật việc cần làm ({done}/{total} xong)"))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let todos = todos_of(&input).ok_or("The list is not valid; send the whole corrected list again.")?;
        let problems = todo_problems(&todos);
        if !problems.is_empty() {
            return Err(format!(
                "The list is not valid; send the whole corrected list again:\n- {}",
                problems.join("\n- ")
            ));
        }
        let note = "The interface is showing the list to the user; do NOT copy the list or this line into the answer.";
        if todos.is_empty() {
            return Ok(format!("{TODO_PREFIX} the list is empty. {note}").into());
        }
        let (done, total) = todo_progress(&todos);
        let next = match todos.iter().find(|t| t.status == TodoStatus::InProgress) {
            Some(running) => format!(" Next: {}.", running.content),
            None if done == total => " The list is closed.".into(),
            None => String::new(),
        };
        Ok(format!("{TODO_PREFIX} ({done}/{total} done). {note}{next}").into())
    }
}
