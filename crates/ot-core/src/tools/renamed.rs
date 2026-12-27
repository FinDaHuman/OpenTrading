//! Tools folded into others: the old name, the tool that took it over, and the `action` / `kind` value it
//! became. Config written for the old names keeps working, and a call by the old name in a resumed
//! conversation runs as the new tool.

use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub old: &'static str,
    pub tool: &'static str,
    pub field: &'static str,
    pub value: &'static str,
    /// The old tool wrote: an agent listing it may not get only the read-only variant.
    pub writes: bool,
}

const fn watchlist(old: &'static str, action: &'static str, writes: bool) -> Renamed {
    Renamed {
        old,
        tool: "watchlist_local",
        field: "action",
        value: action,
        writes,
    }
}

const fn chart(old: &'static str, kind: &'static str) -> Renamed {
    Renamed {
        old,
        tool: "chart_render",
        field: "kind",
        value: kind,
        writes: false,
    }
}

pub const RENAMED: [Renamed; 9] = [
    watchlist("watchlist_local_list", "list", false),
    watchlist("watchlist_local_get", "get", false),
    watchlist("watchlist_local_create", "create", true),
    watchlist("watchlist_local_add", "add", true),
    watchlist("watchlist_local_remove", "remove", true),
    watchlist("watchlist_local_rename", "rename", true),
    watchlist("watchlist_local_delete", "delete", true),
    chart("chart_compare", "compare"),
    chart("chart_depth", "depth"),
];

pub fn renamed(old: &str) -> Option<Renamed> {
    RENAMED.into_iter().find(|r| r.old == old)
}

impl Renamed {
    /// An old-name call's input as the new tool takes it: reshaped, then the action/kind set.
    pub fn input(&self, mut input: Map<String, Value>) -> Map<String, Value> {
        match self.old {
            // It took `title`, `series: [{label, values}]` and a narrower `width`.
            "chart_compare" => {
                let title = input.shift_remove("title").filter(Value::is_string);
                let series = input.shift_remove("series");
                let width = input
                    .shift_remove("width")
                    .filter(|w| w.as_f64().is_some_and(|w| w >= 20.0));
                input.shift_remove("ymin");
                input.shift_remove("ymax");
                if let Some(title) = title {
                    input.entry("symbol").or_insert(title);
                }
                if let Some(Value::Array(series)) =
                    series.filter(|s| s.as_array().is_some_and(|s| s.iter().all(Value::is_object)))
                {
                    let column = |key: &str| series.iter().map(|s| s[key].clone()).collect::<Value>();
                    input.insert("labels".into(), column("label"));
                    input.insert("matrix".into(), column("values"));
                }
                if let Some(width) = width {
                    input.insert("width".into(), width);
                }
            }
            // Its `depth` (levels per side) is chart_render's `levels`.
            "chart_depth" => {
                if let Some(depth) = input.shift_remove("depth") {
                    input.entry("levels").or_insert(depth);
                }
            }
            _ => {}
        }
        input.insert(self.field.into(), self.value.into());
        input
    }
}

/// Whether `matches` accepts the old name of the call `tool` makes with this input.
pub fn renamed_call_matches(matches: impl Fn(&str) -> bool, tool: &str, input: &Value) -> bool {
    RENAMED
        .iter()
        .any(|r| r.tool == tool && matches(r.old) && input[r.field] == r.value)
}

/// The old names of `tool` a pattern list names, and whether that is every one of them.
pub fn renamed_names(matches: impl Fn(&str) -> bool, tool: &str) -> (Vec<Renamed>, bool) {
    let olds: Vec<Renamed> = RENAMED.into_iter().filter(|r| r.tool == tool).collect();
    let matched: Vec<Renamed> = olds.iter().copied().filter(|r| matches(r.old)).collect();
    let all = !olds.is_empty() && matched.len() == olds.len();
    (matched, all)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_calls_become_new_ones() {
        let run = |old: &str, input: Value| {
            Value::Object(renamed(old).unwrap().input(input.as_object().unwrap().clone()))
        };
        assert_eq!(
            run("watchlist_local_add", json!({"name":"a"})),
            json!({"name":"a","action":"add"})
        );
        assert_eq!(
            run("chart_depth", json!({"depth":5})),
            json!({"levels":5,"kind":"depth"})
        );
        assert_eq!(
            run(
                "chart_compare",
                json!({"title":"T","series":[{"label":"A","values":[1]}],"width":10,"ymin":0})
            ),
            json!({"symbol":"T","labels":["A"],"matrix":[[1]],"kind":"compare"})
        );
        assert!(renamed_call_matches(
            |n| n == "watchlist_local_delete",
            "watchlist_local",
            &json!({"action":"delete"})
        ));
        assert!(renamed_names(|n| n.starts_with("watchlist_local_"), "watchlist_local").1);
    }
}
