//! Which skills the model hears about, and which ones a message suggests.

use super::schema::{Activation, Skill};
use crate::tools::patterns::match_tool_pattern;
use indexmap::IndexSet;
use ot_base::{js, re};
use ot_llm::tokens::estimate;
use std::collections::{HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

const MAX_ENTRY_CHARS: usize = 250;

/// Skills the model may see: every `requires_tools` entry matches some tool.
pub fn available_skills<'a>(skills: &'a [Skill], tools: &HashSet<String>) -> Vec<&'a Skill> {
    let has = |pattern: &String| {
        tools.contains(pattern) || !match_tool_pattern(pattern, tools.iter().map(String::as_str)).is_empty()
    };
    skills
        .iter()
        .filter(|s| s.requires_tools.iter().all(has))
        .collect()
}

/// `text` in at most `max` characters, a cut one ending in "…".
fn clip(text: &str, max: usize) -> String {
    if js::len(text) > max {
        format!("{}…", js::head(text, max - 1))
    } else {
        text.to_owned()
    }
}

fn entry(skill: &Skill) -> String {
    let when = skill.when_to_use.as_ref().filter(|w| !w.is_empty());
    let text = when.map_or_else(
        || skill.description.clone(),
        |w| format!("{} Use when: {w}", skill.description),
    );
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("- {}: {}", skill.name, clip(&line, MAX_ENTRY_CHARS))
}

/// Catalog of model-invocable skills within a token budget, and whether it had to be shortened. Over budget:
/// shorten descriptions evenly, then fall back to names only.
pub fn render_catalog(skills: &[&Skill], budget: u64) -> Option<(String, bool)> {
    const HEADER: &str = "The skills below are in-depth analysis guides. Load with load_skill only the skill the question is about (two only when it clearly asks for both), then follow it; a skill that only touches a side topic of the question is not needed. Never guess a skill's content before loading it.";
    let auto: Vec<&&Skill> = skills
        .iter()
        .filter(|s| s.activation == Activation::Auto)
        .collect();
    if auto.is_empty() || budget == 0 {
        return None;
    }
    let list = |line: &dyn Fn(&Skill) -> String| {
        std::iter::once(HEADER.to_owned())
            .chain(auto.iter().map(|s| line(s)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let full = list(&|s| entry(s));
    if estimate(&full) <= budget {
        return Some((full, false));
    }
    // Shrink every description to a common length that fits.
    let count = auto.len() as i64;
    let fixed = estimate(HEADER) as i64 + count * 4;
    let per_entry = ((budget as i64 - fixed) * 4).div_euclid(count);
    if per_entry >= 40 {
        return Some((list(&|s| clip(&entry(s), per_entry as usize)), true));
    }
    Some((list(&|s| format!("- {}", s.name)), true))
}

/// Lower case without Vietnamese diacritics (đ included), so "phan bien" matches "phản biện".
pub fn fold(text: &str) -> String {
    let bare: String = text.nfd().collect();
    re!(r"\p{M}")
        .replace_all(&bare, "")
        .replace('đ', "d")
        .replace('Đ', "D")
        .to_lowercase()
}

/// Whole-word form of a text for keyword matches: ` w1 w2 `.
fn keyword_text(text: &str) -> String {
    format!(
        " {} ",
        re!(r"[^\p{L}\p{N}+]+").replace_all(&fold(text), " ").trim()
    )
}

fn has_keyword(text: &str, keywords: &[String]) -> bool {
    keywords.iter().any(|keyword| {
        let key = keyword_text(keyword);
        !key.trim().is_empty() && text.contains(&key)
    })
}

/// Skills whose trigger keywords appear in the user's message.
pub fn match_triggers<'a>(input: &str, skills: &[&'a Skill]) -> Vec<&'a Skill> {
    let text = keyword_text(input);
    let hit = |s: &&Skill| {
        s.activation != Activation::Manual
            && !has_keyword(&text, &s.exclude_keywords)
            && has_keyword(&text, &s.keywords)
    };
    skills.iter().copied().filter(hit).collect()
}

/// Vietnamese function words (folded) that say nothing about which skill fits.
const STOP_WORDS: &str = " toi ban giup nhe vay khong co la cua va voi the nao gi cho duoc dang nay hay thi mot nhung cac de trong ra sao lai nhu khi neu se da con rat nhieu it hon nhat ve tu den o minh xem lam di oi a u nhi roi luon chi moi cai bao ";

fn terms(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|w| w.len() >= 2 && !STOP_WORDS.contains(&format!(" {w} ")))
        .map(str::to_owned)
        .collect()
}

fn pairs(words: &[String]) -> impl Iterator<Item = String> {
    words.windows(2).map(|w| w.join(" "))
}

/// Soft routing only answers when the best skill scores this much…
const SOFT_MIN_SCORE: f64 = 8.0;
/// …and beats the runner-up by this factor; otherwise the message is ambiguous.
const SOFT_MARGIN: f64 = 1.5;

/// The one skill whose name, description, when_to_use and keywords share the most distinctive words and
/// word pairs with the message (IDF-weighted), when it clearly beats the runner-up. Catches phrasings no
/// keyword lists ("đang ở pha nào", "P/E là gì").
pub fn match_soft<'a>(input: &str, skills: &[&'a Skill]) -> Option<&'a Skill> {
    // The body made routing worse in the eval, so it is left out.
    let features = |skill: &Skill| -> HashSet<String> {
        let name = skill.name.replace('-', " ");
        let about = skill.match_text.as_ref().unwrap_or(&skill.description);
        let when = skill.when_to_use.as_deref().unwrap_or_default();
        [&name, about, when]
            .into_iter()
            .chain(skill.keywords.iter().map(String::as_str))
            .flat_map(|field| {
                let words = terms(field);
                let pairs: Vec<String> = pairs(&words).collect();
                words.into_iter().chain(pairs)
            })
            .collect()
    };
    // The whole corpus counts for the weights: an exclusion must not rescore unrelated skills.
    let docs: Vec<(&Skill, HashSet<String>)> = skills
        .iter()
        .filter(|s| s.activation != Activation::Manual)
        .map(|s| (*s, features(s)))
        .collect();
    let mut seen_in: HashMap<&str, u32> = HashMap::new();
    for feature in docs.iter().flat_map(|(_, features)| features) {
        *seen_in.entry(feature).or_default() += 1;
    }
    let weight =
        |f: &str| ((docs.len() as f64 + 1.0) / (f64::from(seen_in.get(f).copied().unwrap_or(0)) + 0.5)).ln();
    let words = terms(input);
    let pairs: Vec<String> = pairs(&words).collect();
    let asked: IndexSet<String> = words.into_iter().chain(pairs).collect();
    let text = keyword_text(input);
    let mut ranked: Vec<(&Skill, f64)> = docs
        .iter()
        .filter(|(skill, _)| !has_keyword(&text, &skill.exclude_keywords))
        .map(|(skill, features)| {
            (
                *skill,
                asked
                    .iter()
                    .filter(|f| features.contains(*f))
                    .map(|f| weight(f))
                    .sum(),
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (best, score) = *ranked.first()?;
    let next = ranked.get(1).map_or(0.0, |r| r.1);
    (score >= SOFT_MIN_SCORE && score >= SOFT_MARGIN * next).then_some(best)
}

/// Skills to suggest for a message: every keyword hit, plus the soft match when there is one.
pub fn suggest_skills<'a>(input: &str, skills: &[&'a Skill]) -> Vec<&'a Skill> {
    let mut hits = match_triggers(input, skills);
    if let Some(soft) = match_soft(input, skills)
        && !hits.iter().any(|s| s.name == soft.name)
    {
        hits.push(soft);
    }
    hits
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::schema::tests::from_json;
    use super::*;
    use ot_golden::{calls, check_plain, plain};
    use serde_json::{Value, json};

    fn skills(v: &Value) -> Vec<Skill> {
        v.as_array().unwrap().iter().map(from_json).collect()
    }

    fn names(list: &[&Skill]) -> Value {
        list.iter().map(|s| Value::from(s.name.as_str())).collect()
    }

    /// Results hold whole skills: compare the names.
    fn check_names(function: &str, f: impl Fn(&[Value]) -> Value) {
        for case in calls("core/skills/catalog", function) {
            let args: Vec<Value> = case.args.iter().map(plain).collect();
            let want = match plain(&case.outcome.unwrap()) {
                Value::Array(list) => list.iter().map(|s| s["name"].clone()).collect(),
                one => one["name"].clone(),
            };
            assert_eq!(f(&args), want, "{function} {}", args[0]);
        }
    }

    #[test]
    fn as_before() {
        check_plain("core/skills/catalog", "fold", |a| {
            fold(a[0].as_str().unwrap()).into()
        });
        check_plain("core/skills/catalog", "renderCatalog", |a| {
            let skills = skills(&a[0]);
            let budget = a[1].as_f64().unwrap().max(0.0) as u64;
            render_catalog(&skills.iter().collect::<Vec<_>>(), budget).map_or(
                Value::Null,
                |(text, truncated)| json!({ "text": text, "truncated": truncated }),
            )
        });
        check_names("availableSkills", |a| {
            names(&available_skills(
                &skills(&a[0]),
                &serde_json::from_value(a[1].clone()).unwrap(),
            ))
        });
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        check_names("matchTriggers", |a| {
            names(&match_triggers(
                &text(&a[0]),
                &skills(&a[1]).iter().collect::<Vec<_>>(),
            ))
        });
        check_names("suggestSkills", |a| {
            names(&suggest_skills(
                &text(&a[0]),
                &skills(&a[1]).iter().collect::<Vec<_>>(),
            ))
        });
        check_names("matchSoft", |a| {
            json!(match_soft(&text(&a[0]), &skills(&a[1]).iter().collect::<Vec<_>>()).map(|s| s.name.clone()))
        });
    }
}
