//! Masking memory blocks in a list of messages. Two kinds of mask:
//! - for good ("đã bị người dùng xoá"): the store proved the item gone. It replaces the block in the history
//!   the open session keeps, and the items go into one redact line of the session file;
//! - held ("tạm che"): the store is missing or unreadable, or the block's content differs from the stored
//!   version. Only what is sent is masked; the history and the file keep the block, so it comes back once
//!   the store can vouch for it.
//!
//! Only the block's own characters change.

use super::history::{HistoryBlock, ItemRef, memory_lines};
use async_trait::async_trait;
use indexmap::IndexMap;
use ot_llm::message::{Content, Message, Part, ToolOutput};
use serde::{Deserialize, Serialize};

/// Memory items the user deleted, as a redact line of the session file names them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RedactItem {
    Lesson { id: i64, versions: Vec<i64> },
    Thesis { name: String, versions: Vec<i64> },
}

impl RedactItem {
    fn new(item: ItemRef, versions: Vec<i64>) -> Self {
        match item {
            ItemRef::Lesson(id) => Self::Lesson { id, versions },
            ItemRef::Thesis(name) => Self::Thesis { name, versions },
        }
    }

    fn split(&self) -> (ItemRef, &[i64]) {
        match self {
            Self::Lesson { id, versions } => (ItemRef::Lesson(*id), versions),
            Self::Thesis { name, versions } => (ItemRef::Thesis(name.clone()), versions),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockVerdict {
    /// The store holds the item's row, marked deleted: the only proof there is.
    Deleted,
    /// Not in the store, or with other content: it may not be the store that sent the block.
    Mismatch,
    Live,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreCheck {
    /// One verdict per block asked about.
    Checked(Vec<BlockVerdict>),
    Missing,
    Failed(String),
}

/// Whether a memory block in a session's history may stay, asked of memory.db.
#[async_trait]
pub trait RedactionCheck: Send + Sync {
    async fn check(&self, blocks: &[HistoryBlock]) -> StoreCheck;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldWhy {
    Missing,
    Failed(String),
    Mismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub why: HeldWhy,
    pub blocks: usize,
}

impl Held {
    /// What the user is told, once per state.
    pub fn notice(&self) -> String {
        match &self.why {
            HeldWhy::Missing => "Không tìm thấy kho memory; các khối memory trong phiên này tạm được che cho tới khi có lại kho.".into(),
            HeldWhy::Failed(reason) => format!("Kho memory không đọc được: {reason}; các khối memory trong phiên này tạm được che."),
            HeldWhy::Mismatch => "Một số khối memory trong phiên này khác bản đang có trong kho (có thể kho đã được tạo lại); các khối đó tạm được che.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Redaction {
    /// History with masks for good applied: what the open session keeps.
    pub kept: Vec<Message>,
    /// What is sent: `kept` plus held masks.
    pub sent: Vec<Message>,
    /// Items the store confirmed deleted: one redact line in the session file.
    pub record: Vec<RedactItem>,
    /// Some block is held.
    pub held: Option<Held>,
}

fn masked(b: &HistoryBlock) -> String {
    match &b.item {
        ItemRef::Lesson(id) => format!("[Memory · bài học #{id} đã bị người dùng xoá]"),
        ItemRef::Thesis(name) => format!("[Memory · luận điểm {name} đã bị người dùng xoá]"),
    }
}

/// It does not say "deleted", which nothing proved.
fn held(b: &HistoryBlock) -> String {
    let item = match &b.item {
        ItemRef::Lesson(id) => format!("bài học #{id}"),
        ItemRef::Thesis(name) => format!("luận điểm {name}"),
    };
    format!(
        "[Memory · {item} · bản {} tạm che: chưa đối chiếu được với kho]",
        b.version
    )
}

/// Replaces blocks found in these messages.
fn replace_blocks(messages: &[Message], mut edits: Vec<(&HistoryBlock, String)>) -> Vec<Message> {
    let mut out = messages.to_vec();
    // From the end, so earlier ranges keep their offsets.
    edits.sort_by_key(|(b, _)| std::cmp::Reverse((b.message, b.part, b.start)));
    for (block, text) in edits {
        let Some(Content::Parts(parts)) = out.get_mut(block.message).map(|m| &mut m.content) else {
            continue;
        };
        let target = match parts.get_mut(block.part) {
            Some(Part::Text(part)) => &mut part.text,
            Some(Part::ToolResult(part)) => match &mut part.output {
                Some(ToolOutput::Text { value }) => value,
                _ => continue,
            },
            _ => continue,
        };
        target.replace_range(block.start..block.end, &text);
    }
    out
}

/// One entry per item, versions sorted, in order of first appearance.
pub fn merge_items<'a>(items: impl IntoIterator<Item = &'a RedactItem>) -> Vec<RedactItem> {
    let mut merged: IndexMap<ItemRef, Vec<i64>> = IndexMap::new();
    for item in items {
        let (item, versions) = item.split();
        merged.entry(item).or_default().extend(versions);
    }
    merged
        .into_iter()
        .map(|(item, mut versions)| {
            versions.sort_unstable();
            versions.dedup();
            RedactItem::new(item, versions)
        })
        .collect()
}

/// The masks a check's answer calls for. `blocks`: those found in `messages`, with their verdicts.
pub fn apply_check(messages: &[Message], blocks: &[HistoryBlock], check: &StoreCheck) -> Redaction {
    let all_held = |why| Redaction {
        kept: messages.to_vec(),
        sent: replace_blocks(messages, blocks.iter().map(|b| (b, held(b))).collect()),
        record: Vec::new(),
        held: (!blocks.is_empty()).then_some(Held {
            why,
            blocks: blocks.len(),
        }),
    };
    let verdicts = match check {
        StoreCheck::Missing => return all_held(HeldWhy::Missing),
        StoreCheck::Failed(reason) => return all_held(HeldWhy::Failed(reason.clone())),
        StoreCheck::Checked(verdicts) => verdicts,
    };
    let of = |verdict| {
        blocks
            .iter()
            .zip(verdicts)
            .filter(move |(_, v)| **v == verdict)
            .map(|(b, _)| b)
    };
    let for_good = || of(BlockVerdict::Deleted).map(|b| (b, masked(b)));
    let differ = of(BlockVerdict::Mismatch).count();
    let record: Vec<RedactItem> = of(BlockVerdict::Deleted)
        .map(|b| RedactItem::new(b.item.clone(), vec![b.version]))
        .collect();
    Redaction {
        kept: replace_blocks(messages, for_good().collect()),
        sent: replace_blocks(
            messages,
            for_good()
                .chain(of(BlockVerdict::Mismatch).map(|b| (b, held(b))))
                .collect(),
        ),
        record: merge_items(&record),
        held: (differ > 0).then_some(Held {
            why: HeldWhy::Mismatch,
            blocks: differ,
        }),
    }
}

pub async fn redact_history(messages: &[Message], check: &dyn RedactionCheck) -> Redaction {
    let (blocks, _) = memory_lines(messages);
    // No block: the store is never opened and nothing is said (a user who never used the notebook).
    let answer = if blocks.is_empty() {
        StoreCheck::Checked(Vec::new())
    } else {
        check.check(&blocks).await
    };
    apply_check(messages, &blocks, &answer)
}

/// A redact line of a session file applied to the messages before it: blocks of the listed items and versions
/// are masked for good.
pub fn apply_redact_lines(messages: &[Message], items: &[RedactItem]) -> Vec<Message> {
    // A label right after the output cap's mark may be stored text: a line never masks it (the live check
    // never calls it deleted either), so a reloaded session matches what was sent.
    let hit = |b: &&HistoryBlock| {
        b.label_sure
            && items
                .iter()
                .map(RedactItem::split)
                .any(|(i, vs)| i == b.item && vs.contains(&b.version))
    };
    let (blocks, _) = memory_lines(messages);
    replace_blocks(
        messages,
        blocks.iter().filter(hit).map(|b| (b, masked(b))).collect(),
    )
}

/// The messages a summary is written from, with every memory block cut down to its label. A summary is plain
/// text with no label, so a delete could never mask what it copied; the summary model never sees the content
/// instead.
pub fn labels_only(messages: &[Message]) -> Vec<Message> {
    let (blocks, _) = memory_lines(messages);
    let label = |b: &HistoryBlock| {
        format!(
            "{}\n(nội dung đã lược khỏi bản tóm tắt; đọc bằng memory_read)",
            b.label
        )
    };
    replace_blocks(messages, blocks.iter().map(|b| (b, label(b))).collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::memory::history::tests::block;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn messages(v: &Value) -> Vec<Message> {
        serde_json::from_value(v.clone()).unwrap()
    }

    #[test]
    fn as_before() {
        let module = "core/memory/redaction/redact";
        check_plain(module, "applyRedactLines", |a| {
            json!(apply_redact_lines(
                &messages(&a[0]),
                &serde_json::from_value::<Vec<_>>(a[1].clone()).unwrap()
            ))
        });
        check_plain(module, "mergeItems", |a| {
            let lists: Vec<Vec<RedactItem>> = serde_json::from_value(a.to_vec().into()).unwrap();
            json!(merge_items(lists.iter().flatten()))
        });
        check_plain(module, "replaceBlocks", |a| {
            let messages = messages(&a[0]);
            let edits: Vec<(HistoryBlock, String)> = a[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    (
                        block(&e["block"], &messages),
                        e["text"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            json!(replace_blocks(
                &messages,
                edits.iter().map(|(b, t)| (b, t.clone())).collect()
            ))
        });
        check_plain("core/memory/notebook/labels-only", "labelsOnly", |a| {
            json!(labels_only(&messages(&a[0])))
        });
        for case in ot_golden::calls(module, "applyCheck") {
            let state = &case.args[2];
            let check = match state["state"].as_str() {
                Some("missing") => StoreCheck::Missing,
                Some("failed") => StoreCheck::Failed(state["reason"].as_str().unwrap().into()),
                // The verdicts were a function, which a recording cannot hold.
                _ => continue,
            };
            let messages = messages(&ot_golden::plain(&case.args[0]));
            let got = apply_check(&messages, &memory_lines(&messages).0, &check);
            let want = ot_golden::plain(&case.outcome.unwrap());
            assert_eq!(
                (json!(got.kept), json!(got.sent)),
                (want["kept"].clone(), want["sent"].clone())
            );
        }
    }

    #[test]
    fn only_a_proven_delete_is_masked_for_good() {
        let label = |id: i64| {
            format!(
                "[Memory · bài học · #{id} · bản 1 · ghi 01/11/2026 · người dùng tự ghi]\nTiêu đề: T{id}\nTóm tắt: S{id}"
            )
        };
        let text = format!("{}\n\n{}\n\n{}", label(1), label(2), label(3));
        let result = json!([{ "role": "tool", "content": [{ "type": "tool-result", "toolCallId": "c", "toolName": "memory_read", "output": { "type": "text", "value": text } }] }]);
        let messages = messages(&result);
        let (blocks, _) = memory_lines(&messages);
        let verdicts = vec![BlockVerdict::Deleted, BlockVerdict::Mismatch, BlockVerdict::Live];
        let got = apply_check(&messages, &blocks, &StoreCheck::Checked(verdicts));
        let (kept, sent) = (json!(got.kept).to_string(), json!(got.sent).to_string());
        assert!(!kept.contains("S1") && kept.contains("S2") && kept.contains("S3"));
        assert!(
            !sent.contains("S1") && !sent.contains("S2") && sent.contains("S3") && sent.contains("tạm che")
        );
        assert_eq!(
            got.record,
            [RedactItem::Lesson {
                id: 1,
                versions: vec![1]
            }]
        );
        assert!(got.held.unwrap().notice().contains("khác bản đang có"));
    }
}
