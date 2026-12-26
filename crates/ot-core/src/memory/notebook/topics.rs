//! Which subjects a turn is about, from what the user typed only: a subagent's result listing twenty tickers
//! rides in front of the user's words, and counting it would send twenty theses nobody asked for.

use crate::notices::split_notices;
use crate::skills::catalog::fold;
use ot_memory::MatchEntry;
use unicode_normalization::UnicodeNormalization;

/// The user's own words; none when the message holds nothing but notifications.
pub fn typed_text(message: &str) -> Option<String> {
    let (notices, rest) = split_notices(message);
    (notices.is_empty() || !rest.is_empty()).then_some(rest)
}

/// Text without diacritics, in lower case, with one space per run, and for each character the index it came
/// from in the NFC text: folding changes lengths.
fn folded(nfc: &[char]) -> (Vec<char>, Vec<usize>) {
    let (mut text, mut origin) = (Vec::new(), Vec::new());
    for (at, c) in nfc.iter().enumerate() {
        if c.is_whitespace() || *c == '\u{feff}' {
            if text.last() != Some(&' ') {
                text.push(' ');
                origin.push(at);
            }
            continue;
        }
        for f in fold(c.encode_utf8(&mut [0; 4])).chars() {
            text.push(f);
            origin.push(at);
        }
    }
    (text, origin)
}

fn nfc(text: &str) -> Vec<char> {
    text.nfc().collect()
}

/// A name or a question as matching sees it.
pub fn fold_name(text: &str) -> String {
    folded(&nfc(text))
        .0
        .into_iter()
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Where `key` first stands as a whole word.
fn first_word(text: &[char], key: &str) -> Option<usize> {
    let key: Vec<char> = key.chars().collect();
    let edge = |c: Option<&char>| {
        c.is_none_or(|c| !ot_base::re!(r"[\p{L}\p{N}]").is_match(c.encode_utf8(&mut [0; 4])))
    };
    if key.is_empty() {
        return None;
    }
    let starts = text.windows(key.len()).enumerate().filter(|(_, w)| *w == key);
    starts
        .map(|(i, _)| i)
        .find(|i| edge(i.checked_sub(1).and_then(|b| text.get(b))) && edge(text.get(i + key.len())))
}

/// Subjects named in `text`, in order of first appearance. Names match as whole words, ignoring case and
/// diacritics; an uppercase-only one ("TIN") matches only its capitals, so the word "tin" sends no thesis.
pub fn detect_subjects(text: &str, table: &[MatchEntry]) -> Vec<i64> {
    let exact = nfc(text);
    let (loose, origin) = folded(&exact);
    let mut hits: Vec<(usize, std::cmp::Reverse<usize>, i64)> = Vec::new();
    for entry in table {
        let found = entry.aliases.iter().filter_map(|alias| {
            let name: String = alias.nfc().collect::<String>().trim().to_owned();
            let at = if entry.uppercase_only {
                first_word(&exact, &name.to_uppercase())
            } else {
                first_word(&loose, &fold_name(&name)).map(|i| origin[i])
            };
            Some((at?, std::cmp::Reverse(name.chars().count()), entry.subject_id))
        });
        hits.extend(found.min());
    }
    hits.sort_unstable();
    hits.into_iter().map(|(_, _, id)| id).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/topics";
        check_plain(module, "foldName", |a| fold_name(a[0].as_str().unwrap()).into());
        check_plain(module, "typedText", |a| {
            let text = typed_text(a[0].as_str().unwrap());
            json!({ "text": text.clone().unwrap_or_default(), "noticeOnly": text.is_none() })
        });
        check_plain(module, "detectSubjects", |a| {
            let entry = |m: &serde_json::Value| MatchEntry {
                subject_id: m["subjectId"].as_i64().unwrap(),
                aliases: serde_json::from_value(m["aliases"].clone()).unwrap(),
                past_aliases: Vec::new(),
                uppercase_only: m["uppercaseOnly"] == true,
            };
            let table: Vec<MatchEntry> = a[1].as_array().unwrap().iter().map(entry).collect();
            detect_subjects(a[0].as_str().unwrap(), &table).into()
        });
    }
}
