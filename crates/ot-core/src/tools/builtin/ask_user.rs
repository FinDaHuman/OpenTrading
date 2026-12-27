use crate::ask::{AskBroker, AskQuestion, AskResult};
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;
use std::any::Any;
use std::collections::HashSet;
use std::sync::Arc;

/// The model asks the user 1–4 multiple-choice questions. The wait happens in `prepare` (before the tool's
/// timer and lock), so thinking time never times the tool out and never blocks other tools.
struct AskUser(Arc<AskBroker>);

pub fn ask_user(broker: Arc<AskBroker>) -> ToolDef {
    ToolDef::new(
        "ask_user",
        "Asks the user 1–4 multiple-choice questions (2–4 options each; they can always type their own answer). Write the questions and options in Vietnamese. Use when the user must decide: investment horizon, risk level, choosing an option. Do not use when the information is already in the profile or the conversation, or to ask permission to run a tool.",
        tool_schema!("ask_user"),
        AskUser(broker),
    )
}

fn questions(input: &Value) -> Result<Vec<AskQuestion>, String> {
    Vec::<AskQuestion>::deserialize(&input["questions"]).map_err(|e| e.to_string())
}

/// What the schema cannot say: no question and no option twice.
fn duplicates(questions: &[AskQuestion]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (i, q) in questions.iter().enumerate() {
        if !seen.insert(&q.question) {
            out.push(format!("- questions[{i}].question: Duplicate question."));
        }
        let labels: HashSet<&String> = q.options.iter().map(|o| &o.label).collect();
        if labels.len() != q.options.len() {
            out.push(format!("- questions[{i}].options: Duplicate option label."));
        }
    }
    out
}

#[async_trait]
impl Tool for AskUser {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("Hỏi bạn {} câu", input["questions"].as_array()?.len()))
    }

    async fn prepare(
        &self,
        input: &Value,
        ctx: &ToolContext,
    ) -> Result<Option<Arc<dyn Any + Send + Sync>>, String> {
        let questions = questions(input)?;
        let problems = duplicates(&questions);
        if !problems.is_empty() {
            return Err(format!(
                "Invalid arguments for ask_user:\n{}\nFix the arguments and call again.",
                problems.join("\n")
            ));
        }
        Ok(Some(Arc::new(
            self.0.ask(questions, &ctx.cancel, &ctx.call_id).await,
        )))
    }

    async fn execute(&self, _: Value, ctx: ToolContext) -> Result<Reply, String> {
        let result = ctx
            .prepared
            .as_deref()
            .and_then(|p| p.downcast_ref::<AskResult>());
        Ok(result.unwrap_or(&AskResult::Headless).text().into())
    }
}
