use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use jiff::Timestamp;
use jiff::tz::{TimeZone, offset};
use serde_json::Value;

/// Vietnam wall-clock time, so the model never guesses "now".
/// With a moment of its own it always says that one (an eval asks questions about the past).
struct CurrentTime(Option<Timestamp>);

pub fn current_time(at: Option<Timestamp>) -> ToolDef {
    ToolDef::new(
        "current_time",
        "Returns the current date and time in Vietnam (Asia/Ho_Chi_Minh, UTC+7) and the weekday. Use when you need today's date or the current time.",
        tool_schema!("current_time"),
        CurrentTime(at),
    )
}

fn text(now: Timestamp) -> String {
    let at = now.to_zoned_datetime(TimeZone::fixed(offset(7)));
    at.strftime("%A, %d/%m/%Y %H:%M:%S (Vietnam time, UTC+7)\nISO: %Y-%m-%dT%H:%M:%S+07:00")
        .to_string()
}

#[async_trait]
impl Tool for CurrentTime {
    fn summarize(&self, _: &Value) -> Option<String> {
        Some("current_time()".into())
    }

    async fn execute(&self, _: Value, _: ToolContext) -> Result<Reply, String> {
        Ok(text(self.0.unwrap_or_else(Timestamp::now)).into())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn reads_the_clock_in_vietnam() {
        let text = super::text("2026-09-27T17:30:05Z".parse().unwrap());
        assert_eq!(
            text,
            "Monday, 28/09/2026 00:30:05 (Vietnam time, UTC+7)\nISO: 2026-09-28T00:30:05+07:00"
        );
    }
}
