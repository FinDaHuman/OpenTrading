//! Tool names the model sees: `mcp__<server>__<tool>`.

use sha1::{Digest, Sha1};
use std::collections::HashSet;

/// Most providers accept [A-Za-z0-9_-] up to 64 characters.
const MAX: usize = 64;

pub fn sanitize(text: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    // One `_` per UTF-16 unit, as names were made before.
    text.chars()
        .flat_map(|c| {
            if safe(c) {
                vec![c]
            } else {
                vec!['_'; c.len_utf16()]
            }
        })
        .collect()
}

pub fn server_prefix(server: &str) -> String {
    format!("mcp__{}__", sanitize(server))
}

/// Too long, or taken: shortened, with a short hash of the raw identity, so two different tools never share a
/// name. The same names always give the same result.
pub fn tool_name(server: &str, tool: &str, taken: &HashSet<String>) -> String {
    let base = server_prefix(server) + &sanitize(tool);
    if base.len() <= MAX && !taken.contains(&base) {
        return base;
    }
    let mut n = 0;
    loop {
        let salt = if n > 0 { format!("\0{n}") } else { String::new() };
        let hash = format!("{:x}", Sha1::digest(format!("{server}\0{tool}{salt}")));
        let name = format!("{}_{}", &base[..base.len().min(MAX - 9)], &hash[..8]);
        if !taken.contains(&name) {
            return name;
        }
        n += 1;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};

    #[test]
    fn as_before() {
        let module = "core/mcp/naming";
        check_plain(module, "sanitize", |a| sanitize(a[0].as_str().unwrap()).into());
        check_plain(module, "serverPrefix", |a| {
            server_prefix(a[0].as_str().unwrap()).into()
        });
        for case in calls(module, "toolName") {
            let taken = case.args.get(2).and_then(|t| t["v"].as_array());
            let taken = taken
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let got = tool_name(
                case.args[0].as_str().unwrap(),
                case.args[1].as_str().unwrap(),
                &taken,
            );
            assert_eq!(got, case.outcome.unwrap().as_str().unwrap());
        }
    }
}
