//! The whole interface against a model provider of our own: what the user types, what they see.
#![allow(clippy::unwrap_used)]

mod agents;
mod chatting;
mod memory;
mod panels;
mod prompting;
mod screens;
mod shot;
mod shots;
mod turns;

use crate::app::{Act, App, Ui};
use crate::prompt;
use crate::ui::glyph::Glyphs;
use crate::ui::key::Key;
use ot_core::runtime::{Options, Runtime};
use ot_core::tools::ToolDef;
use ot_core::tools::def::{Tool, ToolContext};
use ot_golden::mock::{Mock, Reply};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, timeout};

pub struct Bench {
    pub app: App,
    acts: UnboundedReceiver<Act>,
    pub mock: Mock,
    pub home: TempDir,
    pub work: TempDir,
    pub size: (u16, u16),
}

/// What the provider answers, by its number from 0. Title requests are answered apart and not counted.
fn answers(
    reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static,
) -> impl Fn(&Value, usize) -> Reply + Send + Sync {
    let count = std::sync::atomic::AtomicUsize::new(0);
    move |body, _| {
        if body["tools"].is_null() && body.to_string().contains("tiêu đề") {
            return Reply::text("Định giá FPT");
        }
        reply(body, count.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
    }
}

pub fn write(dir: &Path, name: &str, text: &str) {
    let file = dir.join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn catalog(url: &str) -> Value {
    let model = |id: &str, name: &str| json!({ "id": id, "name": name, "tool_call": true, "reasoning": true, "modalities": { "input": ["text", "image"], "output": ["text"] }, "limit": { "context": 131_072, "output": 32_768 } });
    json!({
        "groq": { "id": "groq", "name": "Groq", "env": ["OT_NO_SUCH_KEY"], "npm": "@ai-sdk/groq", "api": url,
            "models": { "openai/gpt-oss-120b": model("openai/gpt-oss-120b", "GPT OSS 120B"), "moon": model("moon", "Kimi K2") } },
    })
}

impl Bench {
    pub async fn new(reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Self {
        Self::with(json!({}), reply).await
    }

    pub async fn with(config: Value, reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Self {
        let mut bench = Self::unstarted(config, reply).await;
        bench.start(None).await;
        bench
    }

    pub async fn unstarted(
        config: Value,
        reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static,
    ) -> Self {
        let mock = Mock::start(answers(reply)).await;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let paths = ot_base::Home::new(home.path());
        let cache = paths.catalog_cache_file();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(cache, catalog(&mock.url).to_string()).unwrap();
        write(
            home.path(),
            "auth.json",
            r#"{ "groq": { "type": "api", "key": "bi-mat" } }"#,
        );
        let mut all = json!({ "provider": "groq", "model": "openai/gpt-oss-120b", "ui": { "terminalNotify": false, "tips": false } });
        all.as_object_mut()
            .unwrap()
            .extend(config.as_object().unwrap().clone());
        write(home.path(), "config.json", &all.to_string());
        let rt = Runtime::open(
            paths,
            work.path().to_owned(),
            Options {
                scratch: false,
                sandbox: false,
                ..ot_core::runtime::Options::default()
            },
        )
        .unwrap();
        let (send, acts) = tokio::sync::mpsc::unbounded_channel();
        Self {
            app: App::new(Arc::new(rt), Ui(send)),
            acts,
            mock,
            home,
            work,
            size: (100, 32),
        }
    }

    pub async fn start(&mut self, resume: Option<&str>) {
        self.app.start(resume.map(str::to_owned), false);
        self.when(|app| !app.connected.is_empty()).await;
    }

    pub fn frame(&mut self) -> Buffer {
        let area = Rect::new(0, 0, self.size.0, self.size.1);
        let mut buffer = Buffer::empty(area);
        self.app.tick();
        self.app.draw(area, &mut buffer);
        // Whatever is drawn, in any test: the old console of Windows has a letter for it.
        for cell in &buffer.content {
            let shown = Glyphs::Safe.show(cell.symbol());
            assert!(
                shown.chars().all(Glyphs::is_safe),
                "{shown:?} is in no font of the old console"
            );
        }
        buffer
    }

    pub fn screen(&mut self) -> String {
        let buffer = self.frame();
        let mut out = String::new();
        for y in 0..self.size.1 {
            let mut skip = 0;
            let mut row = String::new();
            for x in 0..self.size.0 {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let symbol = buffer[(x, y)].symbol();
                row += symbol;
                skip = crate::ui::text::cells(symbol).saturating_sub(1);
            }
            out += row.trim_end();
            out.push('\n');
        }
        out
    }

    /// News until the app is as asked.
    pub async fn when(&mut self, ready: impl Fn(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.app.tick();
            if ready(&self.app) {
                return;
            }
            assert!(Instant::now() < end, "never came:\n{}", self.screen());
            if let Ok(Some(act)) = timeout(Duration::from_millis(20), self.acts.recv()).await {
                act(&mut self.app);
            }
        }
    }

    pub async fn until(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let screen = self.screen();
            if screen.contains(text) {
                return;
            }
            assert!(Instant::now() < end, "\"{text}\" never showed:\n{screen}");
            if let Ok(Some(act)) = timeout(Duration::from_millis(20), self.acts.recv()).await {
                act(&mut self.app);
            }
        }
    }

    /// Until the provider has heard this many requests.
    pub async fn asked(&mut self, count: usize) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.mock.bodies().len() < count {
            assert!(Instant::now() < end, "never asked:\n{}", self.screen());
            if let Ok(Some(act)) = timeout(Duration::from_millis(5), self.acts.recv()).await {
                act(&mut self.app);
            }
        }
    }

    /// Until nothing runs and nothing more is said.
    pub async fn rest(&mut self) {
        self.when(|app| !app.is_busy()).await;
        while let Ok(Some(act)) = timeout(Duration::from_millis(80), self.acts.recv()).await {
            act(&mut self.app);
        }
        self.when(|app| !app.is_busy()).await;
    }

    pub fn type_in(&mut self, text: &str) {
        for c in text.chars() {
            self.app.key(&Key::named(&c.to_string()));
        }
    }

    /// Keys by name, a space between them, each on its own: not a word being typed.
    pub fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            (self.app.typed, self.app.typing) = ((0, 0), false);
            self.app.key(&Key::named(key));
        }
    }

    pub async fn ask(&mut self, text: &str) {
        self.type_in(text);
        self.press("enter");
        self.rest().await;
    }

    /// Runs a command and waits for what it started.
    pub async fn run(&mut self, line: &str) {
        self.app.close();
        self.app.prompt.set(&plain(line));
        self.app.prompt.dismiss();
        self.press("enter");
        self.rest().await;
    }

    /// The row the cursor of an open list is on.
    pub fn picked(&mut self) -> String {
        let screen = self.screen();
        // Menus are at the bottom: under the question above them and what is typed.
        let row = screen.lines().rfind(|l| l.contains('›')).unwrap_or_default();
        row.split('›')
            .nth(1)
            .unwrap_or_default()
            .trim_matches([' ', '│'])
            .to_owned()
    }

    /// Down until that row is chosen.
    #[track_caller]
    pub fn pick(&mut self, text: &str) {
        for _ in 0..80 {
            if self.picked().contains(text) {
                return;
            }
            self.press("down");
        }
        panic!("no row \"{text}\" in:\n{}", self.screen());
    }

    pub fn config(&self) -> Value {
        ot_base::js::parse(&std::fs::read_to_string(self.home.path().join("config.json")).unwrap()).unwrap()
    }

    pub fn typed(&self) -> String {
        self.app.prompt.draft().shown()
    }

    #[track_caller]
    pub fn sees(&mut self, texts: &[&str]) {
        let screen = self.screen();
        for text in texts {
            assert!(screen.contains(text), "no \"{text}\" in:\n{screen}");
        }
    }

    #[track_caller]
    pub fn lacks(&mut self, texts: &[&str]) {
        let screen = self.screen();
        for text in texts {
            assert!(!screen.contains(text), "\"{text}\" in:\n{screen}");
        }
    }
}

/// What the user wrote last in a request, without what the harness adds in front.
pub fn last_user(body: &Value) -> String {
    let messages = body["messages"].as_array().unwrap();
    let last = &messages.iter().rfind(|m| m["role"] == "user").unwrap()["content"];
    let text = last
        .as_array()
        .map_or(last, |parts| &parts[parts.len() - 1]["text"]);
    text.as_str().unwrap().to_owned()
}

struct Canned(String);

#[async_trait::async_trait]
impl Tool for Canned {
    async fn execute(&self, _: Value, _: ToolContext) -> Result<ot_core::tools::def::Reply, String> {
        Ok(self.0.as_str().into())
    }
}

/// A tool that always says the same.
pub fn tool(name: &str, output: &str) -> ToolDef {
    ToolDef::new(
        name,
        "Demo",
        json!({ "type": "object", "properties": {} }),
        Canned(output.into()),
    )
}

fn plain(text: &str) -> prompt::Draft {
    prompt::Draft::plain(text)
}
