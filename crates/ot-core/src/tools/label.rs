//! A tool call in a few words, for the screen.

use super::ToolRegistry;
use ot_base::js;
use serde_json::Value;

/// Longest label kept. Labels hold the call's arguments uncut so the details can show them all; the
/// collapsed row cuts to the terminal's width. The cap only keeps a heredoc from filling the screen.
const LABEL_MAX: usize = 2000;

pub fn label(registry: &ToolRegistry, name: &str, input: &Value) -> String {
    let own = registry.get(name).and_then(|def| def.tool.summarize(input));
    let text = own.unwrap_or_else(|| {
        let args = js::stringify(input);
        format!(
            "{name}({})",
            if matches!(args.as_str(), "{}" | "null") {
                ""
            } else {
                &args
            }
        )
    });
    if js::len(&text) > LABEL_MAX {
        format!("{}…", js::head(&text, LABEL_MAX - 1))
    } else {
        text
    }
}

/// A label on one short line, for plain-text output (print mode, export headings).
pub fn short_label(text: &str) -> String {
    let flat = ot_base::re!(r"\s+").replace_all(text, " ");
    if js::len(&flat) > 200 {
        format!("{}…", js::head(&flat, 199))
    } else {
        flat.into_owned()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/label", "shortLabel", |a| {
            super::short_label(a[0].as_str().unwrap()).into()
        });
    }
}
