use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::results::{REF_PREFIX, Results};
use async_trait::async_trait;
use ot_base::js;
use serde_json::Value;

/// Leaves room under the default output cap, so a page is never cut in the middle.
const PAGE_CHARS: usize = 25_000;

/// A saved result as it was fetched: the way back to figures an answer already cited.
struct ReadResult(Results);

pub fn read_result(results: Results) -> ToolDef {
    ToolDef::new(
        "read_result",
        "Re-reads, verbatim, a tool result already fetched in this session, exactly as it was fetched. Use when: you need a figure from a pruned result, to match a figure already quoted. Do not use when: you need the latest figure; call the data tool again instead.",
        tool_schema!("read_result"),
        ReadResult(results),
    )
}

#[async_trait]
impl Tool for ReadResult {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("read_result({})", input["id"].as_str()?))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let id = input["id"].as_str().unwrap_or_default();
        let offset = input["offset"].as_u64().unwrap_or(0) as usize;
        let Some(found) = self.0.find(id) else {
            return Ok(format!("Result \"{id}\" is no longer in the open session. Call the data tool again; figures may differ from those already quoted, so state the new time.").into());
        };
        let rest = &found.text[js::head(&found.text, offset).len()..];
        let page = js::head(rest, PAGE_CHARS);
        let left = js::len(rest) - js::len(page);
        let name = found
            .r#ref
            .filter(|_| offset == 0)
            .map(|r| format!("{REF_PREFIX}{r}] "))
            .unwrap_or_default();
        let more = if left > 0 {
            format!(
                "\n[{left} characters left: call again with offset {}]",
                offset + js::len(page)
            )
        } else {
            String::new()
        };
        Ok(format!("[{} · fetched at {}]\n{name}{page}{more}", found.tool, found.at).into())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::results::Evidence;
    use serde_json::json;

    #[tokio::test]
    async fn pages_through_a_long_result() {
        let results = Results::default();
        let text = format!("{}{}", "ă".repeat(PAGE_CHARS), "kết");
        results.remember(Evidence {
            tool: "mcp__ot__quote".into(),
            text,
            ..Evidence::default()
        });
        let tool = ReadResult(results);
        let read = async |input: Value| tool.execute(input, ToolContext::new("c")).await.unwrap().output;
        let first = read(json!({ "id": "r1" })).await;
        assert!(first.starts_with("[mcp__ot__quote · fetched at ") && first.contains("\n[ref r1] ăă"));
        assert!(first.ends_with("[3 characters left: call again with offset 25000]"));
        assert!(
            read(json!({ "id": "r1", "offset": 25_000 }))
                .await
                .ends_with("]\nkết")
        );
        assert!(
            read(json!({ "id": "r9" }))
                .await
                .contains("no longer in the open session")
        );
    }
}
