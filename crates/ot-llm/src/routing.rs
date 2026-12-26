//! OpenRouter provider routing (openrouter.ai/docs/features/provider-routing). One model id there is
//! served by many providers at different quantizations and prices; pinning keeps every request of a run
//! on the same one. Keys are OpenRouter's own, so a block can be copied from their docs; it goes into
//! the request body as `provider`.

use serde_json::{Map, Value};

pub type Routing = Map<String, Value>;

/// The key of the block that applies to every OpenRouter model.
pub const ANY_MODEL: &str = "*";

/// The valid part of one routing block. config.json is edited by hand, so a wrong value is dropped
/// rather than sent: OpenRouter would refuse the whole request for it.
pub fn clean(raw: Option<&Value>) -> Routing {
    let mut out = Map::new();
    let Some(raw) = raw.and_then(Value::as_object) else {
        return out;
    };
    for key in ["order", "only", "ignore", "quantizations"] {
        let items: Vec<Value> = raw
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(Value::from)
            })
            .collect();
        if !items.is_empty() {
            out.insert(key.into(), items.into());
        }
    }
    let mut keep = |key: &str, ok: fn(&Value) -> bool| {
        if let Some(value) = raw.get(key).filter(|v| ok(v)) {
            out.insert(key.into(), value.clone());
        }
    };
    keep("allow_fallbacks", Value::is_boolean);
    keep("require_parameters", Value::is_boolean);
    keep("zdr", Value::is_boolean);
    keep("data_collection", |v| {
        matches!(v.as_str(), Some("allow" | "deny"))
    });
    keep("sort", |v| {
        matches!(v.as_str(), Some("price" | "throughput" | "latency"))
    });
    if let Some(prices) = raw.get("max_price").and_then(Value::as_object) {
        let prices: Map<String, Value> = ["prompt", "completion", "image", "audio", "request"]
            .into_iter()
            .filter_map(|key| Some((key.to_owned(), prices.get(key)?.clone())))
            .filter(|(_, v)| v.is_number() || v.as_str().is_some_and(|s| !s.trim().is_empty()))
            .collect();
        if !prices.is_empty() {
            out.insert("max_price".into(), prices.into());
        }
    }
    out
}

/// The routing for `model` in config `openrouter.routing`: the `"*"` block, then the model's own on top.
pub fn for_model(table: Option<&Value>, model: &str) -> Option<Routing> {
    let table = table?.as_object()?;
    let mut merged = clean(table.get(ANY_MODEL));
    merged.extend(clean(table.get(model)));
    (!merged.is_empty()).then_some(merged)
}

/// One line for logs and the eval plan, e.g. `order deepseek · không fallback · fp8`.
pub fn describe(routing: Option<&Routing>) -> String {
    let empty = Map::new();
    let routing = routing.unwrap_or(&empty);
    let list = |key: &str| -> Option<String> {
        Some(
            routing
                .get(key)?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(","),
        )
    };
    let word = |key: &str| routing.get(key).and_then(Value::as_str);
    let on = |key: &str| routing.get(key).and_then(Value::as_bool);
    let parts: Vec<String> = [
        list("order").map(|v| format!("order {v}")),
        list("only").map(|v| format!("only {v}")),
        list("ignore").map(|v| format!("ignore {v}")),
        (on("allow_fallbacks") == Some(false)).then(|| "không fallback".into()),
        list("quantizations"),
        word("sort").map(|v| format!("sort {v}")),
        (on("require_parameters") == Some(true)).then(|| "require_parameters".into()),
        (on("zdr") == Some(true)).then(|| "zdr".into()),
        word("data_collection").map(|v| format!("data_collection {v}")),
        routing.contains_key("max_price").then(|| "max_price".into()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        "không ghim".into()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/openrouter-routing";
        check_plain(module, "cleanRouting", |a| clean(a.first()).into());
        check_plain(module, "describeRouting", |a| describe(a[0].as_object()).into());
        check_plain(module, "routingFor", |a| {
            for_model(
                a[0].pointer("/openrouter/routing"),
                a[1].as_str().unwrap_or_default(),
            )
            .into()
        });
    }
}
