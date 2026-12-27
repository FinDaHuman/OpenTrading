//! Tool errors as the model and the user read them: one line per wrong parameter, never the input echoed
//! back. Sessions saved by the TypeScript build still hold the AI SDK's raw strings
//! ("AI_InvalidToolInputError: … Value: {the whole input} … [zod JSON]"), so those are read too.

use ot_base::{js, re};
use ot_llm::message::{Content, Message, Part, Role, ToolOutput};
use serde_json::Value;

/// Same cap as a thrown tool error.
const MAX_CHARS: usize = 2000;

fn place(path: &Value) -> String {
    let mut out = String::new();
    for (i, step) in path.as_array().into_iter().flatten().enumerate() {
        match step {
            Value::Number(n) => out.push_str(&format!("[{n}]")),
            _ if i == 0 => out.push_str(step.as_str().unwrap_or_default()),
            _ => out.push_str(&format!(".{}", step.as_str().unwrap_or_default())),
        }
    }
    out
}

/// One wrong parameter, from a zod issue: `{code, path, message, …}`.
pub fn describe_issue(issue: &Value) -> String {
    let field = place(&issue["path"]);
    let at = if field.is_empty() {
        field
    } else {
        format!("{field}: ")
    };
    let message = issue["message"].as_str();
    let bound = |key: &str| {
        issue[key]
            .as_str()
            .map_or_else(|| js::stringify(&issue[key]), str::to_owned)
    };
    match issue["code"].as_str() {
        Some(code @ ("too_small" | "too_big")) => {
            let small = code == "too_small";
            let bound = bound(if small { "minimum" } else { "maximum" });
            let limit = if small { "at least" } else { "at most" };
            match issue["origin"].as_str() {
                Some("array") => return format!("{at}needs {limit} {bound} items"),
                Some("string") => return format!("{at}needs {limit} {bound} characters"),
                _ => {}
            }
            let sign = match (small, issue["inclusive"] == false) {
                (true, true) => ">",
                (true, false) => "≥",
                (false, true) => "<",
                (false, false) => "≤",
            };
            format!("{at}must be {sign} {bound}")
        }
        Some("invalid_type") if message.is_some_and(|m| m.contains("received undefined")) => {
            format!("{at}missing (required)")
        }
        Some("invalid_type") => {
            let expected = match issue["expected"].as_str().unwrap_or("another type") {
                "string" => "a string",
                "number" => "a number",
                "int" => "an integer",
                "boolean" => "true/false",
                "array" => "an array",
                other => other,
            };
            format!("{at}must be {expected}")
        }
        Some("invalid_value") => {
            let values: Vec<String> = issue["values"]
                .as_array()
                .into_iter()
                .flatten()
                .map(js::stringify)
                .collect();
            format!("{at}must be one of: {}", values.join(", "))
        }
        Some("unrecognized_keys") => {
            let keys: Vec<&str> = issue["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("{at}no such parameter {}", keys.join(", "))
        }
        _ => format!("{at}{}", message.unwrap_or("invalid")),
    }
}

pub fn invalid_arguments(tool: &str, issues: &[Value]) -> String {
    let lines: Vec<String> = issues
        .iter()
        .take(10)
        .map(|i| format!("- {}", describe_issue(i)))
        .collect();
    format!(
        "Invalid arguments for {tool}:\n{}\nFix the arguments and call again.",
        lines.join("\n")
    )
}

pub fn not_json(tool: &str) -> String {
    format!("The arguments of {tool} are not valid JSON. Fix the arguments and call again.")
}

fn invalid_input(tool: &str, rest: &str) -> String {
    let issues = rest
        .rsplit_once("Error message: ")
        .and_then(|(_, json)| serde_json::from_str::<Vec<Value>>(json).ok())
        .filter(|list| !list.is_empty() && list.iter().all(|i| i.is_object() || i.is_array()));
    if let Some(issues) = issues {
        return invalid_arguments(tool, &issues);
    }
    if re!("(?i)JSON").is_match(rest) {
        return not_json(tool);
    }
    format!(
        "Invalid arguments for {tool}: {}",
        js::head(strip_prefixes(rest), 300)
    )
}

fn strip_prefixes(text: &str) -> &str {
    let prefix = re!(r"^(?:AI_[0-9A-Za-z_]+Error: |Error repairing tool call: |[0-9A-Za-z_]*Error: )");
    let mut out = text.trim();
    while let Some(m) = prefix.find(out) {
        out = &out[m.end()..];
    }
    out
}

/// A tool error as one clean message.
pub fn tool_error_text(raw: &str) -> String {
    let text = strip_prefixes(raw);
    if let Some(m) = re!(r"(?s)^Invalid input for tool ([^:\s]+): (.*)$").captures(text) {
        return js::head(&invalid_input(&m[1], &m[2]), MAX_CHARS).into();
    }
    if let Some(m) = re!(r"^Model tried to call unavailable tool '([^']+)'").captures(text) {
        return format!("No tool \"{}\".", &m[1]);
    }
    js::head(text, MAX_CHARS).into()
}

/// The same messages with every failed tool result cleaned, so the model never reads the SDK's raw
/// strings of an older session.
pub fn clean_tool_errors(messages: &[Message]) -> Vec<Message> {
    let mut out = messages.to_vec();
    for message in out.iter_mut().filter(|m| m.role == Role::Tool) {
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        for part in parts {
            if let Part::ToolResult(r) = part
                && let Some(ToolOutput::ErrorText { value }) = &mut r.output
            {
                *value = tool_error_text(value);
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        check_plain("core/tools/errors", "toolErrorText", |a| {
            tool_error_text(a[0].as_str().unwrap_or_else(|| a[0]["message"].as_str().unwrap())).into()
        });
        check_plain("core/tools/errors", "cleanToolErrors", |a| {
            json!(clean_tool_errors(
                &serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap()
            ))
        });
    }
}
