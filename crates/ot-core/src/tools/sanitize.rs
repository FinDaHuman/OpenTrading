//! Makes an MCP tool's input schema acceptable to every provider.
//!
//! MCP servers send whatever JSON Schema their framework emits; providers accept different subsets:
//! - `$ref`/`$defs` must be inlined;
//! - arrays need `items`, `required` may only name declared properties, `const` → `enum`;
//! - Gemini only takes string enums and a couple of string formats;
//! - very large schemas eat the context window: compact them.
//!
//! Only keys in *schema positions* are keywords. Keys inside a `properties` map are parameter names: a
//! parameter called `pattern` or `title` must survive untouched.

use ot_base::js;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Flavor {
    #[default]
    Default,
    Gemini,
}

type Node = Map<String, Value>;

/// Keys whose value is a single sub-schema.
const ONE: [&str; 11] = [
    "items",
    "additionalProperties",
    "not",
    "contains",
    "propertyNames",
    "if",
    "then",
    "else",
    "additionalItems",
    "unevaluatedProperties",
    "unevaluatedItems",
];
/// Keys whose value is a list of sub-schemas.
const MANY: [&str; 4] = ["anyOf", "oneOf", "allOf", "prefixItems"];
/// Keys whose value is a name → sub-schema map (the names are data, not keywords).
const MAP: [&str; 5] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
];
/// Keywords that only cost tokens.
const NOISE: [&str; 8] = [
    "$schema",
    "$id",
    "$anchor",
    "$comment",
    "title",
    "examples",
    "$defs",
    "definitions",
];
/// Keywords Gemini rejects.
const GEMINI_DROP: [&str; 11] = [
    "not",
    "if",
    "then",
    "else",
    "patternProperties",
    "propertyNames",
    "dependentSchemas",
    "contains",
    "unevaluatedProperties",
    "unevaluatedItems",
    "additionalItems",
];

/// Applies `f` to every sub-schema of `node`, one level deep.
fn map_children(node: &Node, mut f: impl FnMut(&Value) -> Value) -> Node {
    node.iter()
        .map(|(key, value)| {
            let k = key.as_str();
            let new = match value {
                Value::Array(list) if k == "items" || MANY.contains(&k) => list.iter().map(&mut f).collect(),
                Value::Object(_) if ONE.contains(&k) => f(value),
                Value::Object(map) if MAP.contains(&k) => {
                    map.iter().map(|(name, child)| (name.clone(), f(child))).collect()
                }
                _ => value.clone(),
            };
            (key.clone(), new)
        })
        .collect()
}

/// Resolves local refs (`#/$defs/X`, `#/definitions/X`, `#`). A cycle or an external ref cannot be inlined:
/// it becomes an open object with a hint.
fn inline_refs(node: &Value, root: &Node, stack: &mut Vec<String>) -> Value {
    let Some(node) = node.as_object() else {
        return node.clone();
    };
    let Some(name) = node.get("$ref").and_then(Value::as_str) else {
        return map_children(node, |child| inline_refs(child, root, stack)).into();
    };
    let target = if name == "#" {
        Some(root)
    } else {
        let path = name
            .strip_prefix("#/$defs/")
            .or_else(|| name.strip_prefix("#/definitions/"));
        path.and_then(|path| {
            let path = path.replace("~1", "/").replace("~0", "~");
            let path = percent_decode(&path);
            ["$defs", "definitions"]
                .iter()
                .find_map(|key| root.get(*key)?.get(&path)?.as_object())
        })
    };
    let mut siblings = node.clone();
    siblings.shift_remove("$ref");
    match target.filter(|_| !stack.iter().any(|s| s == name)) {
        Some(target) => {
            let mut merged = target.clone();
            merged.extend(siblings);
            stack.push(name.to_owned());
            let out = inline_refs(&merged.into(), root, stack);
            stack.pop();
            out
        }
        None => {
            let hint = format!("(type {})", name.rsplit('/').next().unwrap_or_default());
            let own = siblings
                .get("description")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty());
            json!({ "type": "object", "description": own.map_or(hint.clone(), |d| format!("{d} {hint}")) })
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = text.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(decoded) => {
                out.push(decoded);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

fn infer_type(node: &Node) -> Option<&'static str> {
    let has = |keys: &[&str]| keys.iter().any(|k| node.contains_key(*k));
    if node.get("properties").is_some_and(Value::is_object)
        || node.get("required").is_some_and(Value::is_array)
    {
        return Some("object");
    }
    if has(&["items", "prefixItems"]) {
        return Some("array");
    }
    if let Some(values) = node
        .get("enum")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
    {
        let whole = |v: &Value| v.as_f64().is_some_and(|n| n.fract() == 0.0);
        return Some(match &values[0] {
            Value::Number(_) if values.iter().all(whole) => "integer",
            Value::Number(_) => "number",
            Value::Bool(_) => "boolean",
            _ => "string",
        });
    }
    if has(&["minimum", "maximum"]) {
        return Some("number");
    }
    has(&["minLength", "maxLength", "pattern", "format"]).then_some("string")
}

fn has_type(node: &Node, name: &str) -> bool {
    node.get("type")
        .is_some_and(|t| t == name || t.as_array().is_some_and(|list| list.iter().any(|t| t == name)))
}

/// Keeps in `required` only names of declared properties.
fn trim_required(node: &mut Node) {
    if let Some(required) = node.get("required").and_then(Value::as_array) {
        let known = node.get("properties").and_then(Value::as_object);
        let declared = |r: &&Value| {
            r.as_str()
                .is_some_and(|r| known.is_some_and(|k| k.contains_key(r)))
        };
        let kept: Vec<Value> = required.iter().filter(declared).cloned().collect();
        if kept.is_empty() {
            node.shift_remove("required");
        } else {
            node.insert("required".into(), kept.into());
        }
    }
}

/// `true` / `{}` = anything; `false` cannot be expressed usefully — treated as anything too.
fn clean(input: &Value, flavor: Flavor) -> Node {
    let gemini = flavor == Flavor::Gemini;
    let Some(input) = input.as_object() else {
        return Node::new();
    };
    let mut node = Node::new();
    for (key, value) in input {
        let k = key.as_str();
        if NOISE.contains(&k) || (gemini && GEMINI_DROP.contains(&k)) {
            continue;
        }
        if k == "const" {
            if !input.contains_key("enum") {
                node.insert("enum".into(), json!([value]));
            }
            continue;
        }
        node.insert(key.clone(), value.clone());
    }
    let combined = ["anyOf", "oneOf", "allOf"].iter().any(|k| node.contains_key(*k));
    if !node.contains_key("type")
        && !combined
        && let Some(name) = infer_type(&node)
    {
        node.insert("type".into(), name.into());
    }
    trim_required(&mut node);
    let open = node.get("additionalProperties").is_some_and(Value::is_object);
    if has_type(&node, "object") && !combined && !node.contains_key("properties") && !open {
        node.insert("properties".into(), json!({}));
    }
    let any_item = || {
        if gemini {
            json!({ "type": "string" })
        } else {
            json!({})
        }
    };
    if has_type(&node, "array") && !node.contains_key("items") && !node.contains_key("prefixItems") {
        node.insert("items".into(), any_item());
    }
    if gemini {
        // Tuples: Gemini wants one items schema.
        if let Some(items) = node.get("items").and_then(Value::as_array) {
            let first = items.first().cloned().unwrap_or_else(any_item);
            node.insert("items".into(), first);
        }
        if let Some(prefix) = node.shift_remove("prefixItems").filter(Value::is_array) {
            let first = prefix.get(0).cloned().unwrap_or_else(any_item);
            node.entry("items").or_insert(first);
        }
        // Changing the type would make the model send "5" where the server expects 5 — so drop the enum and
        // say the allowed values instead.
        let mixed = |v: &&Value| v.as_array().is_some_and(|v| v.iter().any(|v| !v.is_string()));
        if let Some(values) = node.get("enum").filter(mixed) {
            let list: Vec<String> = values
                .as_array()
                .into_iter()
                .flatten()
                .map(js::stringify)
                .collect();
            let own = node
                .get("description")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty());
            let hint = format!("One of: {}.", list.join(", "));
            let text = own.map_or(hint.clone(), |d| format!("{d} {hint}"));
            node.insert("description".into(), text.into());
            node.shift_remove("enum");
        }
        if node
            .get("format")
            .and_then(Value::as_str)
            .is_some_and(|f| !matches!(f, "enum" | "date-time"))
        {
            node.shift_remove("format");
        }
    }
    map_children(&node, |child| clean(child, flavor).into())
}

/// Removes a keyword from every sub-schema (never from the root, never from `properties` names).
fn strip_nested(node: &Node, key: &str, root: bool) -> Node {
    let mut out = node.clone();
    if !root {
        out.shift_remove(key);
    }
    map_children(&out, |child| {
        child
            .as_object()
            .map_or_else(|| child.clone(), |c| strip_nested(c, key, false).into())
    })
}

/// Replaces sub-schemas deeper than `left` levels with an open schema.
fn cut_depth(node: &Node, left: u32, flavor: Flavor) -> Node {
    map_children(node, |child| {
        let Some(object) = child.as_object() else {
            return child.clone();
        };
        if left > 0 {
            return cut_depth(object, left - 1, flavor).into();
        }
        match object.get("type") {
            Some(t) if t == "array" => {
                let item = if flavor == Flavor::Gemini {
                    json!({ "type": "string" })
                } else {
                    json!({})
                };
                json!({ "type": "array", "items": item })
            }
            Some(t) => json!({ "type": t }),
            None => json!({}),
        }
    })
}

/// Above this many characters a tool schema gets compacted.
const COMPACT_OVER_CHARS: usize = 6000;

pub fn sanitize_schema(schema: &Value, flavor: Flavor) -> Value {
    sanitize_within(schema, flavor, COMPACT_OVER_CHARS)
}

fn sanitize_within(schema: &Value, flavor: Flavor, compact_over: usize) -> Value {
    let empty = Node::new();
    let root = schema.as_object().unwrap_or(&empty);
    let mut out = clean(&inline_refs(&root.clone().into(), root, &mut Vec::new()), flavor);
    // The root must be a plain object schema: several providers reject root `additionalProperties` and
    // combinators. A root union ("give path OR url") is flattened: every variant's parameters become optional
    // root parameters, so none is lost; `allOf` parts all apply, so their `required` lists are kept too.
    out.shift_remove("additionalProperties");
    for key in ["allOf", "anyOf", "oneOf"] {
        let Some(variants) = out.get(key).and_then(Value::as_array).cloned() else {
            continue;
        };
        for variant in variants.iter().filter_map(Value::as_object) {
            if let Some(more) = variant.get("properties").and_then(Value::as_object) {
                let mut merged = more.clone();
                merged.extend(
                    out.get("properties")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                );
                out.insert("properties".into(), merged.into());
            }
            if let (true, Some(more)) = (key == "allOf", variant.get("required").and_then(Value::as_array)) {
                let mut required = out
                    .get("required")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                required.extend(
                    more.iter()
                        .filter(|r| !required.contains(r))
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                out.insert("required".into(), required.into());
            }
        }
        out.shift_remove(key);
    }
    trim_required(&mut out);
    out.insert("type".into(), "object".into());
    if !out.get("properties").is_some_and(Value::is_object) {
        out.insert("properties".into(), json!({}));
    }
    let large = |node: &Node| js::len(&js::stringify(&node.clone().into())) > compact_over;
    if large(&out) {
        out = strip_nested(&out, "default", true);
    }
    if large(&out) {
        out = strip_nested(&out, "description", true);
    }
    if large(&out) {
        out = cut_depth(&out, 4, flavor);
    }
    out.into()
}

/// A native tool's schema as the provider gets it: closed objects, as strict providers want them.
pub fn close_objects(schema: &Value) -> Value {
    let Some(node) = schema.as_object() else {
        return schema.clone();
    };
    let mut out = map_children(node, close_objects);
    if has_type(&out, "object") {
        out.entry("additionalProperties").or_insert(false.into());
    }
    out.into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/mcp/schema", "sanitizeSchema", |a| {
            let flavor = if a.get(1).is_some_and(|f| f == "gemini") {
                Flavor::Gemini
            } else {
                Flavor::Default
            };
            let over = a
                .get(2)
                .and_then(Value::as_u64)
                .map_or(COMPACT_OVER_CHARS, |n| n as usize);
            sanitize_within(&a[0], flavor, over)
        });
    }
}
