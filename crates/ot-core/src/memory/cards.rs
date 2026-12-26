//! Suggestion cards: the model proposes saving a constraint, a presentation style or a lesson in a block at
//! the end of its answer:
//!
//! ```text
//! <the_goi_y loai="bai_hoc">
//! tieu_de: …
//! tom_tat: …
//! </the_goi_y>
//! ```
//!
//! Every block is taken out of the answer, valid or not, on every turn: a block never reaches history or the
//! screen. A block with no closing tag (or too long before it closes) only loses its opening line, so a
//! broken tag never swallows the answer after it.

use crate::messages::parts;
use indexmap::IndexMap;
use ot_base::{js, re};
use ot_llm::message::{Content, Message, Part, Role};
use ot_memory::Limit;
use ot_memory::text::required_text;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

const OPEN: &str = "<the_goi_y";
const CLOSE: &str = "</the_goi_y>";
/// From the opening tag to the end of the closing one.
const MAX_BLOCK_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardKind {
    Constraint,
    Style,
    Lesson,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardState {
    Pending,
    Saved,
    Dismissed,
}

/// A card's content, checked here; the UI gives it an id and the turn it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardDraft {
    pub kind: CardKind,
    /// Constraint, style: the rule as the model proposes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Constraint, style: the user's own words this turn, shown next to the proposal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Constraint, style: the rule itself is a whole clause the user typed this turn. Only such a card may be
    /// saved without the form: the quote proves the user typed something, not that a rule the model wrote is
    /// theirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verbatim: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// A block as the model wrote it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawCard {
    /// The `loai` attribute.
    pub kind: Option<String>,
    /// `name: value` lines; none when a line is not one (the block is broken).
    pub fields: Option<IndexMap<String, String>>,
}

/// Where the blocks of `text` start, and where the closed ones end.
fn find_blocks(text: &str) -> Vec<(usize, Option<usize>)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find(OPEN).map(|at| from + at) {
        let end = text[start..].find(CLOSE).map(|at| start + at + CLOSE.len());
        let end = end.filter(|end| js::len(&text[start..*end]) <= MAX_BLOCK_CHARS);
        found.push((start, end));
        from = end.unwrap_or(start + OPEN.len());
    }
    found
}

fn parse(block: &str) -> RawCard {
    let (head, body) = block.split_once('>').unwrap_or((block, CLOSE));
    let kind = re!(r#"loai\s*=\s*"([^"]*)""#)
        .captures(head)
        .map(|m| m[1].to_owned());
    let mut fields = IndexMap::new();
    for line in body
        .strip_suffix(CLOSE)
        .unwrap_or(body)
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let Some(m) = re!(r"^([a-z_]+)\s*:\s*(.*)$")
            .captures(line)
            .filter(|m| !fields.contains_key(&m[1]))
        else {
            return RawCard { kind, fields: None };
        };
        fields.insert(m[1].to_owned(), m[2].trim().to_owned());
    }
    RawCard {
        kind,
        fields: Some(fields),
    }
}

/// The answer without any card block, and the block when it is the only one, closed, at the very end,
/// starting a line, outside a code fence.
pub fn strip_card_blocks(text: &str) -> (String, Option<RawCard>) {
    let blocks = find_blocks(text);
    if blocks.is_empty() {
        return (text.to_owned(), None);
    }
    let mut out = String::new();
    let mut at = 0;
    for (start, end) in &blocks {
        out.push_str(&text[at.min(*start)..*start]);
        // An unclosed block loses the line it opens on, alone.
        at = end.unwrap_or_else(|| text[*start..].find('\n').map_or(text.len(), |nl| start + nl + 1));
    }
    out.push_str(&text[at..]);
    let last = match blocks[..] {
        [(start, Some(end))] => {
            let own_line = start == 0 || text[..start].ends_with('\n');
            let fenced = text[..start].matches("```").count() % 2 == 1;
            (text[end..].trim().is_empty() && own_line && !fenced).then(|| parse(&text[start..end]))
        }
        _ => None,
    };
    (out.trim_end().to_owned(), last)
}

/// A turn's messages with every card block taken out of the assistant's text, cards on or off: a model that
/// imitates a block never gets one into history. Also the block that ends the final answer: the last message
/// is the assistant's, has no tool call, and its last text ends with the only block of the turn.
pub fn strip_card_messages(messages: Vec<Message>) -> (Vec<Message>, Option<RawCard>) {
    let mut blocks = 0;
    let mut last = None;
    let count = messages.len();
    let mut out = messages;
    for (index, message) in out
        .iter_mut()
        .enumerate()
        .filter(|(_, m)| m.role == Role::Assistant)
    {
        let is_final = index + 1 == count && !parts(message).iter().any(|p| matches!(p, Part::ToolCall(_)));
        let mut strip = |text: &mut String, ends: bool| {
            blocks += text.matches(OPEN).count();
            let (clean, card) = strip_card_blocks(text);
            if ends && text.contains(OPEN) {
                last = card;
            }
            *text = clean;
        };
        match &mut message.content {
            Content::Text(text) if text.contains(OPEN) => {
                strip(text, is_final);
                if text.is_empty() {
                    *text = "(đã có câu trả lời)".into();
                }
            }
            Content::Text(_) => {}
            Content::Parts(parts) => {
                let last_text = parts.iter().rposition(|p| matches!(p, Part::Text(_)));
                for (i, part) in parts.iter_mut().enumerate() {
                    if let Part::Text(t) = part
                        && t.text.contains(OPEN)
                    {
                        strip(&mut t.text, is_final && Some(i) == last_text);
                    }
                }
            }
        }
    }
    // Two blocks in the turn, wherever they are: no card.
    (out, last.filter(|_| blocks == 1))
}

/// A quote shorter than this proves little: "tôi", "không" are in most messages.
const MIN_QUOTE_CHARS: usize = 8;

fn norm(text: &str) -> String {
    let text: String = text.nfc().collect();
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `text` without the quotation marks around it.
fn unquoted(text: &str) -> &str {
    let text = text.strip_prefix(['"', '“', '«']).unwrap_or(text);
    text.strip_suffix(['"', '”', '»']).unwrap_or(text)
}

/// The quote is a run of the user's typed words (case, spacing and Unicode form aside).
fn quote_matches(quote: &str, typed: &str) -> bool {
    let quote = norm(unquoted(quote));
    js::len(&quote) >= MIN_QUOTE_CHARS && norm(typed).contains(&quote)
}

/// The rule is a whole clause the user typed: it starts at the start of the message or after a punctuation
/// mark and ends at the end or before one, never a question. A run of words inside a clause is not enough:
/// "khuyến nghị mua VNM" is inside "đừng bao giờ khuyến nghị mua VNM", with the opposite meaning.
fn rule_is_verbatim(rule: &str, typed: &str) -> bool {
    let bare = re!(r"[.!;]+\s*$").replace(rule, "");
    let rule = norm(unquoted(&bare));
    if js::len(&rule) < MIN_QUOTE_CHARS {
        return false;
    }
    let edge = |c: char| ".,;:!\"“”'()-–—".contains(c);
    let typed = norm(typed);
    let starts = typed.char_indices().map(|(at, _)| at);
    starts.filter(|at| typed[*at..].starts_with(&rule)).any(|at| {
        let before = typed[..at].trim_end().chars().next_back();
        let after = typed[at + rule.len()..].trim_start().chars().next();
        before.is_none_or(edge) && after.is_none_or(edge)
    })
}

/// Whether a card block becomes a card. Checked by code, never by the model:
/// - the kind is one the main agent may propose (never a thesis or a decision);
/// - a constraint or style carries the user's own words of this turn, verbatim, so text from a web page, a
///   tool or a subagent cannot become a rule;
/// - every field passes the same limits and secret check as the form.
///
/// `typed`: the user's own words this turn, notifications stripped.
pub fn accept_card(raw: &RawCard, typed: &str) -> Option<CardDraft> {
    let fields = raw.fields.as_ref()?;
    let (kind, wanted): (_, &[(&str, Limit)]) = match raw.kind.as_deref()? {
        "rang_buoc" => (CardKind::Constraint, &[("noi_dung", Limit::ConstraintItem)]),
        "cach_trinh_bay" => (CardKind::Style, &[("noi_dung", Limit::ConstraintItem)]),
        "bai_hoc" => (
            CardKind::Lesson,
            &[("tieu_de", Limit::LessonTitle), ("tom_tat", Limit::LessonSummary)],
        ),
        _ => return None,
    };
    let quoted = kind != CardKind::Lesson;
    let known = |name: &String| wanted.iter().any(|(w, _)| w == name) || (quoted && name == "cau_goc");
    if typed.trim().is_empty() || !fields.keys().all(known) {
        return None;
    }
    let value = |(name, limit): &(&str, Limit)| {
        required_text(name, fields.get(*name).map_or("", String::as_str), *limit).ok()
    };
    let mut values = wanted.iter().map(value).collect::<Option<Vec<_>>>()?.into_iter();
    let none = CardDraft {
        kind,
        text: None,
        quote: None,
        verbatim: None,
        title: None,
        summary: None,
    };
    if !quoted {
        return Some(CardDraft {
            title: values.next(),
            summary: values.next(),
            ..none
        });
    }
    let quote = fields
        .get("cau_goc")
        .map(|q| q.trim())
        .filter(|q| quote_matches(q, typed))?
        .to_owned();
    let text = values.next()?;
    Some(CardDraft {
        verbatim: Some(rule_is_verbatim(&text, typed)),
        text: Some(text),
        quote: Some(quote),
        ..none
    })
}

/// Hides card blocks while an answer streams, with the rules of [`strip_card_blocks`]. Text that may be the
/// start of an opening tag is held back until it is clearly not one. One filter per streamed answer.
#[derive(Default)]
pub struct CardFilter {
    held: String,
    in_block: bool,
}

/// An unclosed block lets its text go, minus the opening line.
fn release(block: &str) -> &str {
    block.split_once('\n').map_or("", |(_, rest)| rest)
}

impl CardFilter {
    pub fn push(&mut self, chunk: &str) -> String {
        self.held.push_str(chunk);
        let mut out = String::new();
        loop {
            if self.in_block {
                if let Some(end) = self.held.find(CLOSE).map(|at| at + CLOSE.len())
                    && js::len(&self.held[..end]) <= MAX_BLOCK_CHARS
                {
                    self.held.drain(..end);
                } else if js::len(&self.held) > MAX_BLOCK_CHARS {
                    // Too long to be a card: it goes on as text, read again from after the opening line.
                    self.held = release(&self.held).to_owned();
                } else {
                    return out;
                }
                self.in_block = false;
            } else if let Some(open) = self.held.find(OPEN) {
                out.extend(self.held.drain(..open));
                self.in_block = true;
            } else {
                let keep = (1..OPEN.len())
                    .rev()
                    .find(|n| self.held.ends_with(&OPEN[..*n]))
                    .unwrap_or(0);
                out.extend(self.held.drain(..self.held.len() - keep));
                return out;
            }
        }
    }

    pub fn end(&mut self) -> String {
        let held = std::mem::take(&mut self.held);
        let rest = if std::mem::take(&mut self.in_block) {
            release(&held).to_owned()
        } else {
            held
        };
        // What an unclosed block let go may hold another block: the same rules apply to it.
        if rest.contains(OPEN) {
            let mut again = Self::default();
            return again.push(&rest) + &again.end();
        }
        rest
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};
    use serde_json::{Value, json};

    fn raw(card: Option<&RawCard>) -> Value {
        let Some(card) = card else { return Value::Null };
        let mut out = json!({});
        if let Some(kind) = &card.kind {
            out["loai"] = kind.as_str().into();
        }
        if let Some(fields) = &card.fields {
            out["fields"] = json!(fields);
        }
        out
    }

    fn with_last(mut out: Value, last: Option<&RawCard>) -> Value {
        if last.is_some() {
            out["last"] = raw(last);
        }
        out
    }

    #[test]
    fn as_before() {
        check_plain("core/memory/cards/block", "stripCardBlocks", |a| {
            let (text, last) = strip_card_blocks(a[0].as_str().unwrap());
            with_last(json!({ "text": text }), last.as_ref())
        });
        check_plain("core/memory/cards/messages", "stripCardMessages", |a| {
            let (messages, last) = strip_card_messages(serde_json::from_value(a[0].clone()).unwrap());
            with_last(json!({ "messages": messages }), last.as_ref())
        });
        let module = "core/memory/cards/check";
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        check_plain(module, "quoteMatches", |a| {
            quote_matches(&text(&a[0]), &text(&a[1])).into()
        });
        check_plain(module, "ruleIsVerbatim", |a| {
            rule_is_verbatim(&text(&a[0]), &text(&a[1])).into()
        });
        check_plain(module, "acceptCard", |a| {
            let card = RawCard {
                kind: a[0]["loai"].as_str().map(str::to_owned),
                fields: serde_json::from_value(a[0]["fields"].clone()).ok(),
            };
            json!(accept_card(&card, &text(&a[1]["typed"])))
        });
    }

    #[test]
    fn streamed_in_any_pieces_it_reads_the_same() {
        for case in calls("core/memory/cards/block", "stripCardBlocks") {
            let text = case.args[0].as_str().unwrap();
            let chars: Vec<char> = text.chars().collect();
            for size in [1, 3, 50] {
                let mut filter = CardFilter::default();
                let mut out: String = chars
                    .chunks(size)
                    .map(|c| filter.push(&c.iter().collect::<String>()))
                    .collect();
                out += &filter.end();
                assert_eq!(
                    out.trim_end(),
                    strip_card_blocks(text).0.trim_end(),
                    "{size}: {text}"
                );
            }
        }
    }
}
