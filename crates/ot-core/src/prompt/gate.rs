//! Conditional lines in `prompts/*.md`: a rule that only makes sense with some tool or for some caller says
//! so where it is written, and assembly leaves it out when the turn does not meet it.
//!
//! - One line: end it with `<!-- khi: shell -->`.
//! - Several lines: a line `<!-- khi: chart_render -->` opens a block, a line `<!-- /khi -->` closes it
//!   (blocks do not nest).
//! - A condition is alternatives split by `|`, each a comma list that must all hold. A term is `terminal` or
//!   `machine` (the prompt profile), `memory` (the notebook is on), or a tool name; `!term` negates it.
//!
//! Tools count when the turn declares them, deferred ones included, so loading a deferred tool never changes
//! the system prompt. An unknown term is an error: a typo would otherwise drop its line without a word.

use ot_base::re;
use std::collections::HashSet;

const TERMS: [&str; 6] = [
    "terminal",
    "machine",
    "memory",
    "shell",
    "chart_render",
    "memory_read",
];

#[derive(Clone, Debug, Default)]
pub struct GateContext {
    pub tools: HashSet<String>,
    /// The caller is a program, not a terminal.
    pub machine: bool,
    /// The notebook is on.
    pub memory: bool,
}

fn term(raw: &str, ctx: &GateContext) -> bool {
    let (negate, name) = raw
        .strip_prefix('!')
        .map_or((false, raw), |name| (true, name.trim()));
    let value = match name {
        "machine" => ctx.machine,
        "terminal" => !ctx.machine,
        "memory" => ctx.memory,
        tool => ctx.tools.contains(tool),
    };
    value != negate
}

/// Whether a `khi:` condition holds; with no context every condition holds (the widest prompt).
pub fn holds(condition: &str, ctx: Option<&GateContext>) -> Result<bool, String> {
    let alternatives: Vec<Vec<&str>> = condition
        .split('|')
        .map(|alt| alt.split(',').map(str::trim).filter(|t| !t.is_empty()).collect())
        .collect();
    for alt in &alternatives {
        if alt.is_empty() {
            return Err(format!("prompt gate: empty alternative in \"khi: {condition}\""));
        }
        for t in alt {
            let name = t.strip_prefix('!').map_or(*t, str::trim);
            if !TERMS.contains(&name) {
                let known = TERMS.join(", ");
                return Err(format!(
                    "prompt gate: unknown term \"{name}\" in \"khi: {condition}\" (known: {known})"
                ));
            }
        }
    }
    Ok(ctx.is_none_or(|ctx| alternatives.iter().any(|alt| alt.iter().all(|t| term(t, ctx)))))
}

/// The prompt text for this turn: lines whose condition fails are dropped, every marker is removed. Without a
/// context every line is kept.
pub fn gate(text: &str, ctx: Option<&GateContext>) -> Result<String, String> {
    let mut out = Vec::new();
    let mut block = None;
    for line in text.split('\n') {
        if let Some(open) = re!(r"^\s*<!--\s*khi:\s*([^>]*?)\s*-->\s*$").captures(line) {
            if block.is_some() {
                return Err("prompt gate: <!-- khi: … --> blocks do not nest".into());
            }
            block = Some(holds(&open[1], ctx)?);
        } else if re!(r"^\s*<!--\s*/khi\s*-->\s*$").is_match(line) {
            block
                .take()
                .ok_or("prompt gate: <!-- /khi --> without an open block")?;
        } else if block != Some(false) {
            match re!(r"\s*<!--\s*khi:\s*([^>]*?)\s*-->\s*$").captures(line) {
                Some(m) if !holds(&m[1], ctx)? => {}
                Some(m) => out.push(&line[..m.get(0).map_or(0, |m| m.start())]),
                None => out.push(line),
            }
        }
    }
    if block.is_some() {
        return Err("prompt gate: <!-- khi: … --> block not closed".into());
    }
    Ok(out.join("\n"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn context(v: Option<&Value>) -> Option<GateContext> {
        let v = v.filter(|v| !v.is_null())?;
        Some(GateContext {
            tools: serde_json::from_value(v["tools"].clone()).unwrap(),
            machine: v["profile"] == "machine",
            memory: v["memory"] == true,
        })
    }

    #[test]
    fn as_before() {
        let or_throws = |r: Result<Value, String>| r.unwrap_or_else(|e| json!({ "throws": e }));
        check_plain("core/prompt/gate", "holds", |a| {
            or_throws(holds(a[0].as_str().unwrap(), context(a.get(1)).as_ref()).map(Value::from))
        });
        check_plain("core/prompt/gate", "gate", |a| match a[0].as_str() {
            Some(text) => or_throws(gate(text, context(a.get(1)).as_ref()).map(Value::from)),
            None => Value::Null,
        });
    }
}
