//! What the scenarios share: a home folder, a catalog, a few tools and a mock provider.

use async_trait::async_trait;
use ot_base::paths::Home;
use ot_core::agent::{Done, Emit, Event, Harness, Turn, TurnError, run};
use ot_core::bundle::Bundle;
use ot_core::prompt::assemble::Prompts;
use ot_core::prompt::clock::Calendar;
use ot_core::tools::builtin::{current_time, todo_write};
use ot_core::tools::{Reply as ToolReply, Tool, ToolContext, ToolDef, ToolRegistry};
use ot_golden::mock::{Mock, Reply};
use ot_llm::catalog::CatalogStore;
use ot_llm::{Message, Role};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct Bench {
    pub mock: Mock,
    pub registry: Arc<ToolRegistry>,
    pub harness: Arc<Harness>,
    pub dir: tempfile::TempDir,
}

type Run = dyn Fn(Value) -> Result<String, String> + Send + Sync;

/// A tool that is one function.
pub struct Quick(Box<Run>);

#[async_trait]
impl Tool for Quick {
    async fn execute(&self, input: Value, _: ToolContext) -> Result<ToolReply, String> {
        (self.0)(input).map(ToolReply::from)
    }
}

struct Hang;

#[async_trait]
impl Tool for Hang {
    async fn execute(&self, _: Value, _: ToolContext) -> Result<ToolReply, String> {
        std::future::pending().await
    }
}

pub fn any() -> Value {
    json!({ "type": "object", "properties": {} })
}

pub fn quick(name: &str, run: impl Fn(Value) -> Result<String, String> + Send + Sync + 'static) -> ToolDef {
    ToolDef::new(name, "a tool", any(), Quick(Box::new(run)))
}

/// A data tool whose server is down.
pub fn failing_source() -> ToolDef {
    quick("mcp__ot__source", |_| {
        Err("MCP server \"ot\" lỗi tạm thời (HTTP 502). Đã thử lại 2 lần.".into())
    })
}

pub fn call(name: &str, input: Value) -> Reply {
    Reply::call("call_1", name, input)
}

impl Bench {
    pub async fn new(reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Self {
        let mock = Mock::start(reply).await;
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let text = json!({ "input": ["text"], "output": ["text"] });
        let model =
            |id: &str, tools: bool| json!({ "id": id, "name": id, "tool_call": tools, "modalities": text });
        let models = json!({ "tooly": model("tooly", true), "plain": model("plain", false) });
        let of = |id: &str, npm: &str| json!({ "id": id, "name": id, "env": [], "npm": npm, "api": mock.url, "models": models });
        let catalog =
            json!({ "groq": of("groq", "@ai-sdk/groq"), "mistral": of("mistral", "@ai-sdk/mistral") });
        std::fs::create_dir_all(home.catalog_cache_file().parent().unwrap()).unwrap();
        std::fs::write(home.catalog_cache_file(), catalog.to_string()).unwrap();
        std::fs::write(
            home.auth_file(),
            json!({ "groq": { "type": "api", "key": "k" }, "mistral": { "type": "api", "key": "k" } })
                .to_string(),
        )
        .unwrap();
        let bundle = Bundle::open(&home).unwrap();
        let harness = Harness {
            catalog: CatalogStore::with_url(&home, "http://127.0.0.1:9/none"),
            prompts: Prompts::shipped(bundle.prompts()),
            calendar: Calendar::load(&bundle.calendar()).unwrap(),
            retry_scale: Some(0.0),
            home,
        };
        let registry = ToolRegistry::default();
        registry.register(current_time(None));
        registry.register(todo_write());
        registry.register(quick("boom", |_| Err("nguồn dữ liệu sập".into())));
        registry.register(ToolDef::new("hang", "waits", any(), Hang));
        let bench = Self {
            mock,
            registry: Arc::new(registry),
            harness: Arc::new(harness),
            dir,
        };
        bench.config(json!({}));
        bench
    }

    /// config.json, with the mock's model unless it says otherwise.
    pub fn config(&self, extra: Value) {
        let mut config = json!({ "provider": "groq", "model": "tooly" });
        config
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        std::fs::write(self.harness.home.config_file(), config.to_string()).unwrap();
    }

    pub fn turn(&self, input: &str) -> Turn {
        let mut turn = Turn::new(self.harness.clone(), self.registry.clone(), input);
        turn.conversation = Some(format!("test-{:p}", Arc::as_ptr(&self.harness)));
        turn
    }

    pub async fn ask(&self, input: &str) -> Ran {
        self.run(self.turn(input)).await
    }

    pub async fn run(&self, turn: Turn) -> Ran {
        self.try_run(turn, |_| {}).await.unwrap()
    }

    pub async fn try_run(
        &self,
        turn: Turn,
        on: impl Fn(&Event) + Send + Sync + 'static,
    ) -> Result<Ran, TurnError> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let emit: Emit = Arc::new(move |event| {
            on(&event);
            seen.lock().unwrap().push(event);
        });
        let done = run(turn, emit).await?;
        let events = events.lock().unwrap().clone();
        Ok(Ran {
            done,
            events,
            sent: self.mock.bodies(),
        })
    }
}

pub struct Ran {
    pub done: Done,
    pub events: Vec<Event>,
    /// Request bodies, from the bench's start.
    pub sent: Vec<Value>,
}

impl Ran {
    pub fn roles(&self) -> Vec<Role> {
        self.done.messages.iter().map(|m| m.role).collect()
    }

    pub fn stored(&self) -> String {
        json(&self.done.messages)
    }

    /// The turn's last message, as text.
    pub fn answer(&self) -> String {
        self.done.messages.last().map(Message::text).unwrap_or_default()
    }

    pub fn shown(&self) -> String {
        self.events
            .iter()
            .filter_map(|e| {
                if let Event::Text(t) = e {
                    Some(t.as_str())
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn has_notice(&self, part: &str) -> bool {
        self.events
            .iter()
            .any(|e| matches!(e, Event::Notice(text) if text.contains(part)))
    }

    pub fn tools(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|e| {
                if let Event::ToolStart { name, .. } = e {
                    Some(name.as_str())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Each finished call: whether it worked, and its output.
    pub fn ends(&self) -> Vec<(bool, &str)> {
        self.events
            .iter()
            .filter_map(|e| {
                if let Event::ToolEnd { ok, output, .. } = e {
                    Some((*ok, output.as_str()))
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn retracts(&self) -> Vec<u8> {
        self.events
            .iter()
            .filter_map(|e| if let Event::Retract(n) = e { Some(*n) } else { None })
            .collect()
    }

    pub fn retries(&self) -> Vec<(u32, u32)> {
        self.events
            .iter()
            .filter_map(|e| {
                if let Event::Retry(r) = e {
                    Some((r.attempt, r.max))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The last message of request `n`.
    pub fn tail(&self, n: usize) -> String {
        json(self.sent[n]["messages"].as_array().unwrap().last().unwrap())
    }

    pub fn tools_off(&self, n: usize) -> bool {
        self.sent[n]["tool_choice"] == "none"
    }

    /// The tools request `n` declared.
    pub fn declared(&self, n: usize) -> Vec<&str> {
        let tools = self.sent[n]["tools"].as_array().into_iter().flatten();
        tools.filter_map(|t| t["function"]["name"].as_str()).collect()
    }
}

pub fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}
