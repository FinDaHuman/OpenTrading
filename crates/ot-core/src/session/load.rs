//! Reading sessions back. Reading never writes.

use super::entry::{Summary, read_message};
use super::images::{images_dir, restore_images};
use crate::compact_marker::is_compact_marker;
use crate::fs::paths::path_key;
use crate::memory::cards::{CardDraft, CardKind, CardState};
use crate::memory::history::memory_lines;
use crate::memory::redaction::StoreCheck;
use crate::memory::redaction::{
    Held, RedactItem, RedactionCheck, apply_check, apply_redact_lines, merge_items,
};
use crate::messages::close_dangling_calls;
use indexmap::IndexMap;
use ot_base::paths::Home;
use ot_llm::Message;
use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;

const INTERRUPTED: &str = "Tool interrupted because the previous session ended midway.";
/// Marks a message that something follows while calls are closed around it; never leaves this module.
const ANCHOR: &str = "\u{0}at";

/// The folder in a session file's meta line, for index lines older than `cwd`.
fn cwd_from_meta(file: &Path) -> Option<String> {
    let mut line = String::new();
    BufReader::new(fs::File::open(file).ok()?)
        .read_line(&mut line)
        .ok()?;
    let entry: Value = ot_base::js::parse(&line).ok()?;
    (entry["type"] == "meta").then(|| entry["cwd"].as_str().map(str::to_owned))?
}

/// Newest first; malformed index lines and sessions whose file is gone are skipped. With `cwd`, only sessions
/// opened in that folder.
pub fn list_sessions(home: &Home, cwd: Option<&Path>) -> Vec<Summary> {
    let root = home.sessions_dir();
    let text = fs::read(root.join("index.jsonl")).unwrap_or_default();
    let mut by_id: IndexMap<String, Summary> = IndexMap::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let Ok(summary) = ot_base::js::parse::<Summary>(line) else {
            continue;
        };
        if [
            &summary.id,
            &summary.file,
            &summary.created_at,
            &summary.updated_at,
        ]
        .iter()
        .any(|t| t.is_empty())
        {
            continue;
        }
        // Put back last, so the map's order is the order of the last write.
        by_id.shift_remove(&summary.id);
        by_id.insert(summary.id.clone(), summary);
    }
    let mut all: Vec<Summary> = by_id
        .into_values()
        .rev()
        .filter(|s| root.join(&s.file).is_file())
        .collect();
    // Two writes in the same millisecond tie: the one written later comes first, the sort being stable.
    all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    for summary in all.iter_mut().filter(|s| s.cwd.is_none()) {
        summary.cwd = cwd_from_meta(&root.join(&summary.file));
    }
    if let Some(key) = cwd.map(path_key) {
        all.retain(|s| s.cwd.as_ref().is_some_and(|c| path_key(Path::new(c)) == key));
    }
    all
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub format: u32,
    pub id: String,
    pub created_at: String,
    pub cwd: String,
    pub prompt_version: Option<String>,
    pub skills: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadedCard {
    pub id: String,
    pub turn: u32,
    pub card: CardDraft,
    pub state: CardState,
    /// What the user saved it as.
    pub saved: Option<(CardKind, i64)>,
    /// How many `display` messages come before it: it follows its turn's answer.
    pub at: usize,
}

/// The tools whose data a turn did not get.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedGaps {
    pub gaps: Vec<String>,
    pub at: usize,
}

#[derive(Clone, Debug)]
pub struct Loaded {
    pub summary: Summary,
    pub meta: Option<Meta>,
    /// History for the model: from the last compaction on.
    pub messages: Vec<Message>,
    /// Everything for the transcript, with each compaction's marker and summary where it happened.
    pub display: Vec<Message>,
    /// Charts drawn, by tool call id.
    pub charts: IndexMap<String, Value>,
    /// User turn texts the harness wrote.
    pub harness: Vec<String>,
    /// Context size after the last turn or compaction, if recorded.
    pub context_tokens: Option<u64>,
    /// Tool calls that had no result and were closed.
    pub patched: usize,
    /// The last turn's number from the file's own lines (the index line may lag behind).
    pub last_turn: u32,
    /// Last state of each card, in file order.
    pub cards: Vec<LoadedCard>,
    pub gaps: Vec<LoadedGaps>,
    /// Redact lines in the file that were applied.
    pub redactions: usize,
    /// Items the store confirmed deleted that no line masked yet: the caller may record them.
    pub confirmed: Vec<RedactItem>,
    /// Blocks held in `display`; `messages` keeps them, as every request is checked again.
    pub held: Option<Held>,
}

/// Reads a session by id or the start of one. Unreadable lines (a write cut by a crash) are skipped. Each
/// redact line masks the blocks before it, where it stands. With `check`, the store is asked once about the
/// blocks left.
pub async fn load_session(
    home: &Home,
    id: &str,
    check: Option<&dyn RedactionCheck>,
) -> Result<Loaded, String> {
    let summary = list_sessions(home, None)
        .into_iter()
        .find(|s| s.id.starts_with(id));
    let summary =
        summary.ok_or_else(|| format!("Không tìm thấy phiên \"{id}\". Gõ /sessions để xem danh sách."))?;
    let root = home.sessions_dir();
    let bytes = fs::read(root.join(&summary.file)).map_err(|e| format!("Không đọc được phiên {id}: {e}"))?;
    let images = root.join(images_dir(&summary.file));
    let mut out = Loaded {
        summary,
        meta: None,
        messages: Vec::new(),
        display: Vec::new(),
        charts: IndexMap::new(),
        harness: Vec::new(),
        context_tokens: None,
        patched: 0,
        last_turn: 0,
        cards: Vec::new(),
        gaps: Vec::new(),
        redactions: 0,
        confirmed: Vec::new(),
        held: None,
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        if let Ok(entry) = ot_base::js::parse::<Value>(line) {
            out.read(&entry, &images);
        }
    }
    if let Some(check) = check {
        out.ask(check).await;
    }
    out.close_calls();
    Ok(out)
}

impl Loaded {
    fn read(&mut self, entry: &Value, images: &Path) {
        let list = |key: &str| entry[key].as_array().map(Vec::as_slice).unwrap_or_default();
        match entry["type"].as_str().unwrap_or_default() {
            "meta" => self.meta = Meta::deserialize(entry).ok(),
            "message" => {
                // A damaged message is dropped alone; the rest of the session still loads.
                let Some(message) = read_message(&entry["message"]) else {
                    return;
                };
                let mut message = [message];
                restore_images(&mut message, &entry["images"], images);
                self.messages.extend(message.clone());
                self.display.extend(message);
            }
            "compact" if entry["messages"].is_array() => {
                // Refs index the stored list, damaged messages included.
                let stored: Vec<Option<Message>> = list("messages").iter().map(read_message).collect();
                let mut messages: Vec<Message> = stored
                    .iter()
                    .map(|m| m.clone().unwrap_or_else(|| Message::user("")))
                    .collect();
                restore_images(&mut messages, &entry["images"], images);
                let mut good = stored.iter().map(Option::is_some);
                messages.retain(|_| good.next() == Some(true));
                // The marker and summary (absent when only tool results were pruned).
                if messages.first().is_some_and(is_compact_marker) {
                    self.display.extend(messages.iter().take(2).cloned());
                }
                self.messages = messages;
                self.context_tokens = entry["after"].as_f64().map(|n| n as u64);
            }
            "turn_end" => {
                // A line with its number says it; an older one is the previous number plus one.
                let own = entry["turn"].as_u64().filter(|n| *n > 0);
                self.last_turn = own.map_or(self.last_turn + 1, |n| n as u32);
                self.context_tokens = entry["contextTokens"]
                    .as_f64()
                    .map(|n| n as u64)
                    .or(self.context_tokens);
                let gaps: Vec<String> = list("dataGaps")
                    .iter()
                    .filter_map(|g| g.as_str().map(str::to_owned))
                    .collect();
                if !gaps.is_empty() {
                    self.gaps.push(LoadedGaps {
                        gaps,
                        at: self.display.len(),
                    });
                }
            }
            "chart" if entry["data"].is_object() => {
                if let Some(id) = entry["callId"].as_str() {
                    self.charts.insert(id.into(), entry["data"].clone());
                }
            }
            "harness" => self.harness.extend(entry["text"].as_str().map(str::to_owned)),
            "card" => self.card(entry),
            "redact" => {
                let items = Vec::<RedactItem>::deserialize(&entry["items"]).unwrap_or_default();
                if !items.is_empty() {
                    self.messages = apply_redact_lines(&self.messages, &items);
                    self.display = apply_redact_lines(&self.display, &items);
                    self.redactions += 1;
                }
            }
            _ => {}
        }
    }

    fn card(&mut self, entry: &Value) {
        let (Some(id), Ok(state)) = (entry["id"].as_str(), CardState::deserialize(&entry["state"])) else {
            return;
        };
        let saved = &entry["saved"];
        let saved = CardKind::deserialize(&saved["group"])
            .ok()
            .zip(saved["id"].as_i64());
        if let Some(known) = self.cards.iter_mut().find(|c| c.id == id) {
            known.state = state;
            known.saved = saved.or(known.saved);
        } else if let (Ok(card), Some(turn)) = (CardDraft::deserialize(entry), entry["turn"].as_u64()) {
            let (id, turn, at) = (id.to_owned(), turn as u32, self.display.len());
            self.cards.push(LoadedCard {
                id,
                turn,
                card,
                state,
                saved,
                at,
            });
        }
    }

    /// One look at the store for both lists; each is masked with its own blocks.
    async fn ask(&mut self, check: &dyn RedactionCheck) {
        let model = memory_lines(&self.messages).0;
        let shown = memory_lines(&self.display).0;
        let all = [&model[..], &shown[..]].concat();
        if all.is_empty() {
            return;
        }
        let answer = check.check(&all).await;
        let part = |from: usize, count: usize| match &answer {
            StoreCheck::Checked(v) => StoreCheck::Checked(v[from..from + count].to_vec()),
            other => other.clone(),
        };
        let kept = apply_check(&self.messages, &model, &part(0, model.len()));
        let view = apply_check(&self.display, &shown, &part(model.len(), shown.len()));
        self.confirmed = merge_items(kept.record.iter().chain(&view.record));
        self.held = kept.held.or(view.held);
        self.messages = kept.kept;
        self.display = view.sent;
    }

    /// Closing calls may insert results: a card or gap line stays after the message it followed.
    fn close_calls(&mut self) {
        let (messages, patched) = close_dangling_calls(std::mem::take(&mut self.messages), INTERRUPTED);
        (self.messages, self.patched) = (messages, patched);
        for (i, message) in self.display.iter_mut().enumerate() {
            message.extra.insert(ANCHOR.into(), (i + 1).into());
        }
        self.display = close_dangling_calls(std::mem::take(&mut self.display), INTERRUPTED).0;
        let anchors: Vec<Option<u64>> = self
            .display
            .iter_mut()
            .map(|m| m.extra.shift_remove(ANCHOR)?.as_u64())
            .collect();
        let place = |at: usize| {
            let found = anchors.iter().position(|a| *a == Some(at as u64)).map(|i| i + 1);
            if at == 0 {
                0
            } else {
                found.unwrap_or(at.min(anchors.len()))
            }
        };
        self.cards.iter_mut().for_each(|c| c.at = place(c.at));
        self.gaps.iter_mut().for_each(|g| g.at = place(g.at));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::{Session, SessionInfo, TurnInfo};
    use super::*;
    use crate::memory::CardOutcome;
    use crate::memory::history::HistoryBlock;
    use crate::memory::redaction::BlockVerdict;
    use ot_llm::message::Part;
    use serde_json::json;
    use std::path::PathBuf;

    fn golden_home() -> Home {
        Home::new(PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/golden/home-0.7.0"
        )))
    }

    #[tokio::test]
    async fn a_session_of_0_7_0_reads_the_same() {
        let home = golden_home();
        let old = ot_golden::json("home-0.7.0/expected.json");
        assert_eq!(json!(list_sessions(&home, None)), old["sessions"]);
        let id = old["sessionId"].as_str().unwrap();
        let loaded = load_session(&home, &id[..15], None).await.unwrap();
        let want = ot_golden::plain(&old["loaded"]);
        assert_eq!(json!(loaded.summary), want["summary"]);
        assert_eq!(json!(loaded.messages), want["messages"]);
        // Its picture was an image part, which 0.7.0 did store.
        assert_eq!(json!(loaded.display), want["display"]);
        assert_eq!(
            json!([loaded.context_tokens, loaded.last_turn, loaded.patched]),
            json!([want["contextTokens"], want["lastTurn"], want["patched"]])
        );
        assert_eq!(
            (
                loaded.meta.unwrap().prompt_version.as_deref(),
                loaded.charts.len()
            ),
            (Some("abc"), 1)
        );
    }

    /// 0.7.0 cut titles and results by UTF-16 unit.
    #[tokio::test]
    async fn half_an_emoji_does_not_lose_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let from = golden_home().sessions_dir();
        let old = std::fs::read_to_string(from.join("index.jsonl")).unwrap();
        let line = old.lines().next().unwrap();
        let summary: Value = serde_json::from_str(line).unwrap();
        let file = summary["file"].as_str().unwrap();
        let to = home.sessions_dir();
        std::fs::create_dir_all(to.join(file).parent().unwrap()).unwrap();
        let title = summary["title"].as_str().unwrap();
        std::fs::write(to.join("index.jsonl"), line.replace(title, "tăng \\ud83d") + "\n").unwrap();
        let text = std::fs::read_to_string(from.join(file)).unwrap();
        let cut = r#"{"type":"message","ts":"2026-11-01T08:00:00.000Z","message":{"role":"user","content":"cắt \ud83d"}}"#;
        std::fs::write(to.join(file), format!("{text}{cut}\n")).unwrap();
        assert_eq!(list_sessions(&home, None)[0].title, "tăng \u{fffd}");
        let whole = load_session(&golden_home(), summary["id"].as_str().unwrap(), None)
            .await
            .unwrap();
        let loaded = load_session(&home, summary["id"].as_str().unwrap(), None)
            .await
            .unwrap();
        assert_eq!(loaded.messages.len(), whole.messages.len() + 1);
        assert_eq!(loaded.messages.last().unwrap().text(), "cắt \u{fffd}");
    }

    fn message(v: Value) -> Message {
        serde_json::from_value(v).unwrap()
    }

    fn info() -> SessionInfo {
        SessionInfo {
            cwd: "/w".into(),
            ..SessionInfo::default()
        }
    }

    #[tokio::test]
    async fn pictures_come_back_and_a_lost_one_is_a_placeholder() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let session = Session::create(&home);
        let file = |data: &str| json!({ "type": "file", "data": data, "mediaType": "image/png" });
        let user = message(
            json!({ "role": "user", "content": [{ "type": "text", "text": "xem [Image #1]" }, file("iVBORw0KGgo="), file("QUJD")] }),
        );
        session.append_turn(
            &[user.clone(), Message::assistant("ok")],
            info(),
            TurnInfo::default(),
        );
        session.append_compact(super::super::CompactTrigger::Manual, 9, 3, &[user]);
        let path = session.path().unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("iVBORw0KGgo="));
        let images = path.with_extension("images");
        let stored: Vec<PathBuf> = fs::read_dir(&images)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        // Each picture once, although two lines name it.
        assert_eq!(stored.len(), 2);
        let load = async || load_session(&home, &session.id, None).await.unwrap();
        let loaded = load().await;
        for list in [&loaded.messages, &loaded.display] {
            let pictures = crate::messages::parts(&list[0])
                .iter()
                .filter(|p| matches!(p, Part::Image(_)));
            assert_eq!(pictures.count(), 2);
        }
        fs::write(&stored[0], "khác").unwrap();
        let pictures = load().await.messages[0].as_parts();
        assert_eq!(pictures.iter().filter(|p| matches!(p, Part::Image(_))).count(), 1);
    }

    #[tokio::test]
    async fn cards_and_gaps_stay_after_their_answer() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let session = Session::create(&home);
        let card = CardDraft {
            kind: CardKind::Style,
            text: Some("bảng".into()),
            quote: Some("dùng bảng".into()),
            verbatim: Some(true),
            title: None,
            summary: None,
        };
        let call = message(
            json!({ "role": "assistant", "content": [{ "type": "tool-call", "toolCallId": "c", "toolName": "t", "input": {} }] }),
        );
        session.note_card("g1", &card);
        session.note_chart("c", &json!({ "kind": "line" }));
        session.note_harness("mẫu");
        let gaps = TurnInfo {
            data_gaps: vec!["quote".into()],
            ..TurnInfo::default()
        };
        session.append_turn(&[Message::user("a"), call, Message::assistant("b")], info(), gaps);
        session.append_card_state(&CardOutcome {
            id: "g1".into(),
            kind: CardKind::Style,
            state: CardState::Saved,
            saved: Some((CardKind::Style, 4)),
        });
        session.append_turn(
            &[Message::user("c"), Message::assistant("d")],
            info(),
            TurnInfo::default(),
        );
        let loaded = load_session(&home, &session.id, None).await.unwrap();
        // The call was closed: its result moved what follows by one.
        assert_eq!(
            (loaded.patched, loaded.display.len(), loaded.gaps[0].at),
            (1, 6, 4)
        );
        let found = &loaded.cards[0];
        assert_eq!(
            (found.at, found.turn, found.state, found.saved, &found.card),
            (4, 1, CardState::Saved, Some((CardKind::Style, 4)), &card)
        );
        assert_eq!(
            (loaded.harness.as_slice(), loaded.charts.len(), loaded.last_turn),
            (&["mẫu".to_owned()][..], 1, 2)
        );
        assert!(loaded.display.iter().all(|m| m.extra.is_empty()));
    }

    fn read_lesson(id: i64) -> Vec<Message> {
        let text = format!(
            "[Memory · bài học · #{id} · bản 1 · ghi 01/11/2026 · người dùng tự ghi]\nTiêu đề: T\nTóm tắt: BIMAT-{id}"
        );
        let call = json!({ "role": "assistant", "content": [{ "type": "tool-call", "toolCallId": format!("c{id}"), "toolName": "memory_read", "input": {} }] });
        let result = json!({ "role": "tool", "content": [{ "type": "tool-result", "toolCallId": format!("c{id}"), "toolName": "memory_read", "output": { "type": "text", "value": text } }] });
        vec![
            Message::user("đọc"),
            message(call),
            message(result),
            Message::assistant("xong"),
        ]
    }

    struct Store(BlockVerdict);

    #[async_trait::async_trait]
    impl RedactionCheck for Store {
        async fn check(&self, blocks: &[HistoryBlock]) -> StoreCheck {
            StoreCheck::Checked(vec![self.0; blocks.len()])
        }
    }

    #[tokio::test]
    async fn deleted_memory_does_not_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let session = Session::create(&home);
        session.append_turn(&read_lesson(7), info(), TurnInfo::default());
        session.append_redaction(&[RedactItem::Lesson {
            id: 7,
            versions: vec![1],
        }]);
        session.append_turn(&read_lesson(8), info(), TurnInfo::default());
        let load =
            async |check: Option<&dyn RedactionCheck>| load_session(&home, &session.id, check).await.unwrap();
        let has = |messages: &[Message], text: &str| json!(messages).to_string().contains(text);
        let plain = load(None).await;
        assert!(!has(&plain.messages, "BIMAT-7") && has(&plain.messages, "BIMAT-8") && plain.redactions == 1);
        let gone = load(Some(&Store(BlockVerdict::Deleted))).await;
        assert!(!has(&gone.messages, "BIMAT-8") && !has(&gone.display, "BIMAT-8"));
        assert_eq!(
            gone.confirmed,
            [RedactItem::Lesson {
                id: 8,
                versions: vec![1]
            }]
        );
        // What nothing proved is only held on screen: each request is checked again.
        let held = load(Some(&Store(BlockVerdict::Mismatch))).await;
        assert!(has(&held.messages, "BIMAT-8") && !has(&held.display, "BIMAT-8") && held.held.is_some());
    }

    #[tokio::test]
    async fn bad_lines_cost_only_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let session = Session::create(&home);
        session.append_turn(
            &[Message::user("a"), Message::assistant("b")],
            info(),
            TurnInfo::default(),
        );
        let add = |file: &Path, text: &str| {
            let old = fs::read_to_string(file).unwrap();
            fs::write(file, format!("{old}{text}\n")).unwrap();
        };
        add(
            &session.path().unwrap(),
            "{\"type\":\"message\",\"message\":{\"role\":\"user\",\"content\":7}}\n{\"type\":\"redact\",\"items\":[{\"kind\":\"x\"}]}\n{\"type\":\"card\",\"id\":\"z\",\"state\":\"saved\"}\n{\"type\":\"mới\"}\n{\"type\":\"turn_end\"}\ncắt",
        );
        add(
            &home.sessions_dir().join("index.jsonl"),
            "{\"id\":\"x\",\"file\":\"y\"}\n7\ncắt",
        );
        let loaded = load_session(&home, &session.id, None).await.unwrap();
        assert_eq!(
            (
                loaded.messages.len(),
                loaded.last_turn,
                loaded.cards.len(),
                loaded.redactions
            ),
            (2, 2, 0, 0)
        );
        assert_eq!(list_sessions(&home, Some(Path::new("/w"))).len(), 1);
        assert!(list_sessions(&home, Some(Path::new("/khác"))).is_empty());
        assert!(load_session(&home, "nope", None).await.is_err());
    }
}
