//! Fits the reminder part of a turn under the memory budget of its tier, so the core never cuts a labelled
//! block, a note or the index. Lengths are measured as the core prints recalled items: "- " before each, one
//! new line between.

use crate::memory::{MAX_CHARS, MAX_RECALLED};
use crate::prompt::budget::{Tier, budget};
use ot_base::js;

/// What memory may take on `tier`, in characters (the core counts four to a token); with no tier, what fits
/// every model.
pub fn char_limit(tier: Option<Tier>) -> usize {
    let tokens = budget("memory", tier.unwrap_or(Tier::C)).unwrap_or(u64::MAX / 4);
    (tokens as usize * 4).min(MAX_CHARS)
}

pub fn recalled_length<'a>(items: impl IntoIterator<Item = &'a str>) -> usize {
    items
        .into_iter()
        .map(|item| js::len(item) + 3)
        .sum::<usize>()
        .saturating_sub(1)
}

pub struct PackBlock {
    pub text: String,
    /// Lines to send instead when the block fits the limit but not this turn.
    pub if_roomless: Vec<String>,
    /// When the block alone is longer than the limit.
    pub if_too_long: Vec<String>,
}

/// The first item holds every note and pointer; each block is an item of its own. Order is priority: notes,
/// then blocks as given, then the pointers, since a placed block outranks a pointer to another one. A line with
/// no room is left for a later turn.
pub fn pack(notes: Vec<String>, blocks: Vec<PackBlock>, chars: usize) -> Vec<String> {
    let items = |lines: &[String], placed: &[String]| {
        let first = (!lines.is_empty()).then(|| lines.join("\n"));
        first
            .into_iter()
            .chain(placed.iter().cloned())
            .collect::<Vec<_>>()
    };
    let fits = |lines: &[String], placed: &[String]| {
        let items = items(lines, placed);
        items.len() <= MAX_RECALLED && recalled_length(items.iter().map(String::as_str)) <= chars
    };
    let with = |list: &[String], more: &[String]| [list, more].concat();
    let mut lines: Vec<String> = Vec::new();
    for note in notes {
        if fits(&with(&lines, std::slice::from_ref(&note)), &[]) {
            lines.push(note);
        }
    }
    let (mut placed, mut pointers): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for block in blocks {
        if recalled_length([block.text.as_str()]) > chars {
            pointers.extend(block.if_too_long);
        } else if fits(
            &with(&lines, &pointers),
            &with(&placed, std::slice::from_ref(&block.text)),
        ) {
            placed.push(block.text);
        } else {
            pointers.extend(block.if_roomless);
        }
    }
    for pointer in pointers {
        if fits(&with(&lines, std::slice::from_ref(&pointer)), &placed) {
            lines.push(pointer);
        }
    }
    items(&lines, &placed)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};
    use serde_json::Value;

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/pack";
        let tier = |v: Option<&Value>| match v.and_then(Value::as_str) {
            Some("A") => Some(Tier::A),
            Some("B") => Some(Tier::B),
            Some("C") => Some(Tier::C),
            _ => None,
        };
        check_plain(module, "recallCharLimit", |a| char_limit(tier(a.first())).into());
        check_plain(module, "indexCharLimit", |a| char_limit(tier(a.first())).into());
        check_plain(module, "recalledLength", |a| {
            recalled_length(a[0].as_array().unwrap().iter().map(|s| s.as_str().unwrap())).into()
        });
        for case in calls(module, "packRecall") {
            let texts = |v: &Value| {
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l["text"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
            let block = |b: &Value| PackBlock {
                text: b["text"].as_str().unwrap().into(),
                if_roomless: texts(&b["ifRoomless"]),
                if_too_long: texts(&b["ifTooLong"]),
            };
            let limits = case.args.get(1);
            assert_eq!(limits.map_or(5, |l| l["items"].as_u64().unwrap()), 5);
            let chars = limits.map_or(1200, |l| l["chars"].as_u64().unwrap() as usize);
            let blocks = case.args[0]["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(block)
                .collect();
            assert_eq!(
                Value::from(pack(texts(&case.args[0]["lines"]), blocks, chars)),
                case.outcome.unwrap()["items"]
            );
        }
    }
}
