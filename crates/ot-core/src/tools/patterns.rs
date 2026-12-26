//! Tools a skill's `requires_tools` entry names, so skill authors need not know `mcp__server__tool` naming.

/// Characters a tool name may not hold become `_`.
pub fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn glob(text: &str) -> String {
    text.split('*')
        .map(sanitize)
        .collect::<Vec<_>>()
        .join("[A-Za-z0-9_-]*")
}

/// Forms of `pattern`:
/// - a full name: `mcp__opentrading__vn_quote_history`, `current_time`;
/// - `server/tool`: `opentrading/vn_quote_history`;
/// - a bare tool name, matching built-ins or any server's tool: `vn_quote_history`.
///
/// `*` matches any run of name characters in each form.
pub fn match_tool_pattern<'a>(pattern: &str, names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Vec::new();
    }
    let body = match pattern.split_once('/') {
        Some((server, tool)) if !server.is_empty() => format!("mcp__{}__{}", glob(server), glob(tool)),
        _ if pattern.starts_with("mcp__") => glob(pattern),
        _ => format!("(mcp__[A-Za-z0-9_-]+__)?{}", glob(pattern)),
    };
    let Ok(regex) = ot_base::Regex::new(&format!("^{body}$")) else {
        return Vec::new();
    };
    names.into_iter().filter(|n| regex.is_match(n)).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/patterns", "matchToolPattern", |a| {
            let names: Vec<String> = serde_json::from_value(a[1].clone()).unwrap();
            super::match_tool_pattern(a[0].as_str().unwrap(), names.iter().map(String::as_str)).into()
        });
    }
}
