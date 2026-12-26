//! Checks a call's arguments against the tool's own schema, for the keywords our schemas use.

use super::errors::{describe_issue, invalid_arguments, not_json};
use ot_base::js;
use serde_json::{Map, Value, json};

/// The arguments of a call, parsed and checked. The error is what the model reads.
pub fn read_input(tool: &str, text: &str, schema: Option<&Value>) -> Result<Value, String> {
    let input: Value =
        serde_json::from_str(if text.trim().is_empty() { "{}" } else { text }).map_err(|_| not_json(tool))?;
    let mut issues = Vec::new();
    if let Some(schema) = schema {
        check(schema, &input, &mut Vec::new(), &mut issues);
    }
    if issues.is_empty() {
        Ok(input)
    } else {
        Err(invalid_arguments(tool, &issues))
    }
}

/// What is wrong with a value, a line each.
pub fn problems(schema: &Value, value: &Value) -> Vec<String> {
    let mut issues = Vec::new();
    check(schema, value, &mut Vec::new(), &mut issues);
    issues.iter().map(describe_issue).collect()
}

fn is_type(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|n| n.fract() == 0.0),
        _ => true,
    }
}

fn check(schema: &Value, value: &Value, path: &mut Vec<Value>, issues: &mut Vec<Value>) {
    let mut fail = |fields: Value| {
        let mut issue = json!({ "path": path });
        if let (Some(issue), Value::Object(fields)) = (issue.as_object_mut(), fields) {
            issue.extend(fields);
        }
        issues.push(issue);
    };
    if let Some(options) = schema["anyOf"].as_array() {
        let fits = |option: &Value| {
            let mut found = Vec::new();
            check(option, value, &mut Vec::new(), &mut found);
            found.is_empty()
        };
        if !options.iter().any(fits) {
            fail(json!({ "code": "invalid_union", "message": "Invalid input" }));
        }
        return;
    }
    if let Some(name) = schema["type"].as_str()
        && !is_type(value, name)
    {
        let expected = if name == "integer" && !value.is_number() {
            "number"
        } else {
            name
        };
        let expected = if expected == "integer" { "int" } else { expected };
        return fail(json!({ "code": "invalid_type", "expected": expected }));
    }
    let allowed = schema["enum"]
        .as_array()
        .cloned()
        .or_else(|| Some(vec![schema.get("const")?.clone()]));
    if let Some(values) = allowed.filter(|values| !values.contains(value)) {
        return fail(json!({ "code": "invalid_value", "values": values }));
    }
    let mut bound = |origin: &str, size: f64, low: &str, high: &str| {
        if let Some(limit) = schema.get(low).filter(|l| l.as_f64().is_some_and(|l| size < l)) {
            fail(json!({ "code": "too_small", "origin": origin, "minimum": limit }));
        }
        if let Some(limit) = schema.get(high).filter(|l| l.as_f64().is_some_and(|l| size > l)) {
            fail(json!({ "code": "too_big", "origin": origin, "maximum": limit }));
        }
    };
    match value {
        Value::String(text) => {
            bound("string", js::len(text) as f64, "minLength", "maxLength");
            let pattern = schema["pattern"]
                .as_str()
                .and_then(|p| ot_base::Regex::new(p).ok());
            if pattern.is_some_and(|p| !p.is_match(text)) {
                let message = format!("must match {}", schema["pattern"]);
                fail(json!({ "code": "invalid_format", "message": message }));
            }
        }
        Value::Number(n) => {
            let n = n.as_f64().unwrap_or_default();
            bound("number", n, "minimum", "maximum");
            if let Some(limit) = schema
                .get("exclusiveMinimum")
                .filter(|l| l.as_f64().is_some_and(|l| n <= l))
            {
                fail(
                    json!({ "code": "too_small", "origin": "number", "minimum": limit, "inclusive": false }),
                );
            }
            if let Some(limit) = schema
                .get("exclusiveMaximum")
                .filter(|l| l.as_f64().is_some_and(|l| n >= l))
            {
                fail(json!({ "code": "too_big", "origin": "number", "maximum": limit, "inclusive": false }));
            }
        }
        Value::Array(items) => {
            bound("array", items.len() as f64, "minItems", "maxItems");
            if let Some(schema) = schema.get("items") {
                for (i, item) in items.iter().enumerate() {
                    path.push(i.into());
                    check(schema, item, path, issues);
                    path.pop();
                }
            }
        }
        Value::Object(fields) => {
            let none = Map::new();
            let known = schema["properties"].as_object().unwrap_or(&none);
            for name in schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !fields.contains_key(name) {
                    let path: Vec<&Value> = path.iter().collect();
                    let mut path = json!(path);
                    if let Some(path) = path.as_array_mut() {
                        path.push(name.into());
                    }
                    issues.push(
                        json!({ "path": path, "code": "invalid_type", "message": "received undefined" }),
                    );
                }
            }
            for (name, value) in fields {
                let schema = known
                    .get(name)
                    .or(schema.get("additionalProperties").filter(|a| a.is_object()));
                if let Some(schema) = schema {
                    path.push(name.as_str().into());
                    check(schema, value, path, issues);
                    path.pop();
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(tool: &str, schema: &Value, input: &str) -> String {
        read_input(tool, input, Some(schema)).err().unwrap_or_default()
    }

    #[test]
    fn names_each_wrong_parameter() {
        let ask = crate::tool_schema!("ask_user");
        let ok = r#"{"questions":[{"header":"Rủi ro","question":"Mức nào?","options":[{"label":"Thấp"},{"label":"Cao"}]}]}"#;
        assert_eq!(error("ask_user", &ask, ok), "");
        let bad = r#"{"questions":[{"header":"","question":7,"options":[{"label":"Thấp"}],"extra":1}]}"#;
        assert_eq!(
            error("ask_user", &ask, bad),
            "Invalid arguments for ask_user:\n- questions[0].header: needs at least 1 characters\n- questions[0].question: must be a string\n- questions[0].options: needs at least 2 items\nFix the arguments and call again."
        );
        assert!(error("ask_user", &ask, "{}").contains("- questions: missing (required)"));
        assert!(error("ask_user", &ask, "{\"questions\":").contains("are not valid JSON"));
        let read = crate::tool_schema!("read_result");
        assert!(error("read_result", &read, r#"{"id":"r1","offset":-1}"#).contains("offset: must be ≥ 0"));
        assert!(
            error("read_result", &read, r#"{"id":"r1","offset":1.5}"#).contains("offset: must be an integer")
        );
        let todo = crate::tool_schema!("todo_write");
        let bad = r#"{"todos":[{"content":"a","status":"doing"}]}"#;
        assert!(
            error("todo_write", &todo, bad)
                .contains("todos[0].status: must be one of: \"pending\", \"in_progress\"")
        );
    }
}
