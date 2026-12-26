//! The binding of one turn, run before any hook and before the first request: the investor profile (main agent
//! only) and the user's constraints (every agent). A source that failed to read holds the turn unless the user
//! chose, for this turn, to run without it; a source that read is always sent.

use super::escape::escape_text;
use crate::profile::{ProfileRead, read_profile};
use crate::prompt::assemble::Role;
use crate::timed::Limits;
use async_trait::async_trait;
use ot_base::paths::Home;
use ot_llm::Target;
use ot_llm::tokens::estimate;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct ConstraintLine {
    pub id: i64,
    pub version: i64,
    pub text: String,
}

/// Why a source could not be read: shown to the user, and in short to the model or the main agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceFailure {
    pub file: PathBuf,
    /// Short Vietnamese reason, never the file's content.
    pub reason: String,
    /// Will not pass on its own (newer schema, foreign file, damaged data): the message then shows a way out.
    pub lasting: bool,
    pub newer_schema: bool,
}

/// The user's constraints, read at the start of every turn whatever /config chose for memory.
#[async_trait]
pub trait ConstraintReader: Send + Sync {
    async fn read(&self, role: Role) -> Result<Vec<ConstraintLine>, SourceFailure>;
}

/// The sources a turn is bound by. As the user's choice for one turn: which of them to run without. Never
/// stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub profile: bool,
    pub constraints: bool,
}

/// Why a turn was not sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hold {
    Unreadable {
        profile: Option<SourceFailure>,
        constraints: Option<SourceFailure>,
    },
    TooLarge {
        model: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bound {
    /// The filtered profile (main agent only).
    pub profile: Option<String>,
    /// The rendered constraint block; none when there is no constraint.
    pub constraints: Option<String>,
    /// The note naming the failed sources the user chose to run without.
    pub unread: Option<String>,
}

const CONSTRAINT_HEADING: &str = "Ràng buộc của người dùng (người dùng tự ghi, luôn áp dụng):";

/// A heading, then one "- [#id · bản N] text" line per entry, escaped; nothing at all for no entry. The one
/// format of the constraint block and of the notebook's style list.
pub fn labelled_list(heading: &str, items: &[ConstraintLine]) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let line = |c: &ConstraintLine| escape_text(&format!("- [#{} · bản {}] ", c.id, c.version), &c.text);
    std::iter::once(heading.to_owned())
        .chain(items.iter().map(line))
        .collect()
}

/// With no constraint there is no heading at all: an empty list could read as "the user set no limits".
fn render_constraints(lines: &[ConstraintLine]) -> Option<String> {
    (!lines.is_empty()).then(|| labelled_list(CONSTRAINT_HEADING, lines).join("\n"))
}

impl Sources {
    /// A fixed sentence for the model, which must not read a missing source as "no limits".
    fn unread_note(self) -> String {
        let names = match (self.profile, self.constraints) {
            (true, true) => "Hồ sơ nhà đầu tư và ràng buộc của người dùng",
            (true, false) => "Hồ sơ nhà đầu tư của người dùng",
            _ => "Ràng buộc của người dùng",
        };
        format!(
            "{names} không nạp được ở lượt này; người dùng đã chọn chạy tiếp. Không giả định người dùng không có giới hạn nào."
        )
    }

    /// The button that runs the turn without them.
    pub fn waive_label(self) -> String {
        let names = match (self.profile, self.constraints) {
            (true, true) => "hồ sơ và ràng buộc",
            (true, false) => "hồ sơ",
            _ => "ràng buộc",
        };
        format!("Chạy lượt này không có {names}")
    }
}

/// What the /memory screen says when the notebook is off but constraints exist.
pub fn still_apply_line(count: usize) -> String {
    format!("{count} ràng buộc vẫn áp dụng khi tắt Sổ ghi nhớ. Bật Sổ ghi nhớ để xem, sửa hoặc xoá.")
}

impl Hold {
    /// The sources that failed.
    pub fn failed(&self) -> Sources {
        match self {
            Self::Unreadable { profile, constraints } => Sources {
                profile: profile.is_some(),
                constraints: constraints.is_some(),
            },
            Self::TooLarge { .. } => Sources::default(),
        }
    }

    pub fn message(&self, role: Role) -> String {
        let (profile, constraints) = match self {
            Self::TooLarge { model } if role == Role::Main => {
                return format!(
                    "Chưa gửi: ràng buộc của bạn không vừa ngữ cảnh của model {model}. Chọn model khác trong /model."
                );
            }
            Self::TooLarge { model } => {
                return format!(
                    "Agent con không chạy: ràng buộc của người dùng không vừa ngữ cảnh của model {model}. Chọn model có ngữ cảnh lớn hơn cho loại agent này."
                );
            }
            Self::Unreadable { profile, constraints } => (profile.as_ref(), constraints.as_ref()),
        };
        if role == Role::Subagent {
            // A subagent never reads the profile; its result goes to the main agent, not to the user's screen.
            let reason = constraints
                .or(profile)
                .map_or("lỗi không rõ", |f| f.reason.as_str());
            return format!("Agent con không chạy: không đọc được ràng buộc của người dùng ({reason}).");
        }
        let profile = profile.map(|f| format!("không đọc được hồ sơ nhà đầu tư (INVESTOR.md): {}", f.reason));
        let rules = constraints.map(|f| {
            format!(
                "không đọc được ràng buộc trong kho memory ({}): {}",
                f.file.display(),
                f.reason
            )
        });
        let parts: Vec<String> = profile.into_iter().chain(rules).collect();
        let mut lines = vec![format!("Chưa gửi câu hỏi: {}.", parts.join("; "))];
        // A lasting store error gets a way out; the app itself never deletes or repairs the file.
        if let Some(failure) = constraints.filter(|f| f.lasting) {
            let move_away = "nếu không cần các ràng buộc trong kho này nữa, chuyển file trên ra chỗ khác.";
            let newer = if failure.newer_schema {
                "dùng phiên bản OpenTrading mới hơn; hoặc, "
            } else {
                ""
            };
            lines.push(format!("Cách xử lý: {newer}{move_away}"));
            lines.push("OpenTrading không tự xoá hay sửa file này.".into());
        }
        lines.join("\n")
    }
}

type Reads = (
    Result<Option<String>, SourceFailure>,
    Result<Vec<ConstraintLine>, SourceFailure>,
);

async fn read_both(home: &Home, role: Role, reader: Option<&dyn ConstraintReader>) -> Reads {
    let profile = async {
        // A subagent works for the main agent: it never gets the investor profile, so it is not read.
        if role == Role::Subagent {
            return Ok(None);
        }
        match read_profile(home, Limits::default()).await {
            ProfileRead::None => Ok(None),
            ProfileRead::Loaded(text) => Ok(Some(text)),
            ProfileRead::Failed { file, reason } => Err(SourceFailure {
                file,
                reason,
                ..SourceFailure::default()
            }),
        }
    };
    let constraints = async {
        match reader {
            Some(reader) => reader.read(role).await,
            None => Ok(Vec::new()),
        }
    };
    tokio::join!(profile, constraints)
}

/// Reads both sources for a turn; held when a source failed and was not waived.
pub async fn bind_turn(
    home: &Home,
    role: Role,
    reader: Option<&dyn ConstraintReader>,
    waive: Sources,
) -> Result<Bound, Hold> {
    let (profile, constraints) = read_both(home, role, reader).await;
    let failed = Sources {
        profile: profile.is_err(),
        constraints: constraints.is_err(),
    };
    if (failed.profile && !waive.profile) || (failed.constraints && !waive.constraints) {
        // The message and the run-anyway button name every failed source, so one choice covers the turn.
        return Err(Hold::Unreadable {
            profile: profile.err(),
            constraints: constraints.err(),
        });
    }
    Ok(Bound {
        profile: profile.unwrap_or_default(),
        constraints: render_constraints(&constraints.unwrap_or_default()),
        unread: (failed != Sources::default()).then(|| failed.unread_note()),
    })
}

/// Compaction and /context: not an answer turn, and idle compaction runs while the user is away, so nobody
/// could answer a hold. A failed source is left out, never held; each gets a line for /context.
pub async fn bind_lenient(
    home: &Home,
    role: Role,
    reader: Option<&dyn ConstraintReader>,
) -> (Bound, Vec<String>) {
    let (profile, constraints) = read_both(home, role, reader).await;
    let line =
        |what: &str, f: &SourceFailure| format!("Không đọc được {what} ({}); lượt sau sẽ bị hoãn.", f.reason);
    let unreadable = profile
        .as_ref()
        .err()
        .map(|f| line("hồ sơ nhà đầu tư", f))
        .into_iter()
        .chain(constraints.as_ref().err().map(|f| line("ràng buộc", f)))
        .collect();
    let bound = Bound {
        profile: profile.unwrap_or_default(),
        constraints: render_constraints(&constraints.unwrap_or_default()),
        unread: None,
    };
    (bound, unreadable)
}

/// Room kept for the answer: a model that can only just read the rules but not reply is no use.
const ANSWER_ROOM_TOKENS: f64 = 4096.0;

/// Held when the role's identity layer plus the whole constraint block plus room to answer cannot fit the
/// model. Only with at least one constraint and a known context size: the message says "your constraints do
/// not fit", which is only true then.
pub fn check_fits(bound: &Bound, identity: &str, target: &Target) -> Result<(), Hold> {
    let limit = target.info().and_then(|m| m.limit);
    let (Some(constraints), Some(limit)) = (&bound.constraints, limit) else {
        return Ok(());
    };
    let Some(context) = limit.context.filter(|c| *c > 0.0) else {
        return Ok(());
    };
    let answer = limit.output.unwrap_or(ANSWER_ROOM_TOKENS).min(ANSWER_ROOM_TOKENS);
    let needed = (estimate(identity) + estimate(constraints)) as f64 + answer;
    if needed >= context {
        Err(Hold::TooLarge {
            model: target.model.clone(),
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn lines(v: &Value) -> Vec<ConstraintLine> {
        let line = |c: &Value| ConstraintLine {
            id: c["id"].as_i64().unwrap(),
            version: c["version"].as_i64().unwrap(),
            text: c["text"].as_str().unwrap().into(),
        };
        v.as_array().unwrap().iter().map(line).collect()
    }

    fn sources(v: &Value) -> Sources {
        let has = |name: &str| v.as_array().unwrap().iter().any(|s| s == name);
        Sources {
            profile: has("profile"),
            constraints: has("constraints"),
        }
    }

    #[test]
    fn as_before() {
        let module = "core/memory/binding/render";
        let failure = |v: &Value| {
            v.is_object().then(|| SourceFailure {
                file: v["file"].as_str().unwrap().into(),
                reason: v["reason"].as_str().unwrap().into(),
                lasting: v["lasting"] == true,
                newer_schema: v["newerSchema"] == true,
            })
        };
        check_plain(module, "labelledList", |a| {
            json!(labelled_list(a[0].as_str().unwrap(), &lines(&a[1])))
        });
        check_plain(module, "renderConstraints", |a| {
            json!(render_constraints(&lines(&a[0])))
        });
        check_plain(module, "stillApplyLine", |a| {
            still_apply_line(a[0].as_u64().unwrap() as usize).into()
        });
        check_plain(module, "unreadNote", |a| sources(&a[0]).unread_note().into());
        check_plain(module, "waiveLabel", |a| sources(&a[0]).waive_label().into());
        check_plain(module, "holdMessage", |a| {
            let hold = match a[0]["kind"].as_str() {
                Some("too-large") => Hold::TooLarge {
                    model: a[0]["model"].as_str().unwrap().into(),
                },
                _ => Hold::Unreadable {
                    profile: failure(&a[0]["profile"]),
                    constraints: failure(&a[0]["constraints"]),
                },
            };
            hold.message(if a[1] == "subagent" {
                Role::Subagent
            } else {
                Role::Main
            })
            .into()
        });
    }

    struct Rules(Result<Vec<ConstraintLine>, SourceFailure>);

    #[async_trait]
    impl ConstraintReader for Rules {
        async fn read(&self, _: Role) -> Result<Vec<ConstraintLine>, SourceFailure> {
            self.0.clone()
        }
    }

    #[tokio::test]
    async fn a_failed_source_holds_the_turn_until_it_is_waived() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let ok = Rules(Ok(vec![ConstraintLine {
            id: 1,
            version: 2,
            text: "Không margin".into(),
        }]));
        let bound = bind_turn(&home, Role::Main, Some(&ok), Sources::default())
            .await
            .unwrap();
        assert!(
            bound
                .constraints
                .unwrap()
                .ends_with("- [#1 · bản 2] Không margin")
        );

        let broken = Rules(Err(SourceFailure {
            reason: "hỏng".into(),
            ..SourceFailure::default()
        }));
        let hold = bind_turn(
            &home,
            Role::Main,
            Some(&broken),
            Sources {
                profile: true,
                constraints: false,
            },
        )
        .await;
        assert_eq!(
            hold.unwrap_err().failed(),
            Sources {
                profile: false,
                constraints: true
            }
        );
        let waived = Sources {
            profile: false,
            constraints: true,
        };
        let bound = bind_turn(&home, Role::Main, Some(&broken), waived).await.unwrap();
        assert!(bound.unread.unwrap().contains("Không giả định"));
        let (bound, unreadable) = bind_lenient(&home, Role::Main, Some(&broken)).await;
        assert_eq!((bound, unreadable.len()), (Bound::default(), 1));

        // A broken profile holds the main agent; a subagent never reads it.
        std::fs::create_dir(home.dir().join("INVESTOR.md")).unwrap();
        assert!(
            bind_turn(&home, Role::Main, None, Sources::default())
                .await
                .is_err()
        );
        assert!(
            bind_turn(&home, Role::Subagent, None, Sources::default())
                .await
                .is_ok()
        );
    }

    #[test]
    fn constraints_that_do_not_fit_hold_the_turn() {
        let target = |context: f64| {
            let provider =
                json!({ "id": "p", "models": { "m": { "id": "m", "limit": { "context": context } } } });
            Target {
                provider: std::sync::Arc::new(serde_json::from_value(provider).unwrap()),
                model: "m".into(),
            }
        };
        let bound = Bound {
            constraints: Some("x".repeat(4000)),
            ..Bound::default()
        };
        assert!(check_fits(&bound, "", &target(5096.0)).is_err());
        assert!(check_fits(&bound, "", &target(5097.0)).is_ok());
        assert!(check_fits(&Bound::default(), "", &target(10.0)).is_ok());
    }
}
