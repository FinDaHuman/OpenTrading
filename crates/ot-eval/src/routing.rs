//! Whether the model gets to see the right tool and the right skill. Offline, on the captured catalog of the
//! data server: what a keyword `tool_search` on the question loads, and which skills the prompt suggests.
//! Models write their own queries, so tool numbers stand in for the real ones; they still move with hints,
//! descriptions and synonyms the same way. Live: which skill, or which kind of subagent, a model picks.

use ot_base::paths::Home;
use ot_core::ablation::Ablations;
use ot_core::chat::{Resolved, describe_error};
use ot_core::prompt::assemble::{Input, Role, assemble};
use ot_core::prompt::budget::Tier;
use ot_core::runtime::{Options, Runtime};
use ot_core::skills::catalog::{available_skills, suggest_skills};
use ot_core::skills::schema::Activation;
use ot_core::tools::ToolContext;
use ot_core::tools::loaded::LOADED_PREFIX;
use ot_core::tools::run::run_tool;
use ot_llm::effort::low_thinking;
use ot_llm::request::ToolDef;
use ot_llm::retry::RetryOptions;
use ot_llm::{Message, Request, Role as Speaker, ToolChoice};
use ot_mcp::{Error, Tape};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Deserialize)]
pub struct Case {
    pub id: u32,
    /// `dev` to tune on, `heldout` to report. Never changed.
    pub split: String,
    pub q: String,
    /// Any of these counts; empty: no skill should be suggested; absent: not scored.
    pub skills: Option<Vec<String>>,
    /// Tools of the data server by their own names; any one loaded counts.
    pub tools: Option<Vec<String>>,
    pub note: Option<String>,
}

pub fn cases() -> Result<Vec<Case>, String> {
    #[derive(Deserialize)]
    struct Set {
        cases: Vec<Case>,
    }
    let set: Set = serde_json::from_str(&crate::read(&crate::fixture("eval-routing.json"))?)
        .map_err(|e| e.to_string())?;
    Ok(set.cases)
}

const SERVER: &str = "opentrading";

/// The data server as it was captured: it lists its tools and does nothing else.
struct Captured(Value);

impl Tape for Captured {
    fn answer(&self, _: &str, method: &str, _: &Value) -> Option<Result<Value, Error>> {
        Some(match method {
            "initialize" => Ok(
                json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {} }, "serverInfo": { "name": SERVER, "version": "" } }),
            ),
            "tools/list" => Ok(json!({ "tools": self.0["tools"] })),
            other => Err(Error::Other(format!("captured server: {other}"))),
        })
    }

    fn heard(&self, _: &str, _: &str, _: &Value, _: &Value) {}

    fn is_all(&self) -> bool {
        true
    }
}

/// The app's own tools, the captured catalog, the shipped skills and agents. `home`: an empty folder.
pub async fn harness(home: &Path) -> Result<Runtime, String> {
    let servers =
        json!({ "mcpServers": { SERVER: { "type": "http", "url": "https://captured.invalid/mcp" } } });
    std::fs::write(home.join("mcp.json"), servers.to_string()).map_err(|e| e.to_string())?;
    let runtime = Runtime::open(Home::new(home), home.to_owned(), Options::default())?;
    let catalog = serde_json::from_str(&crate::read(&crate::fixture("mcp-catalog/opentrading.json"))?)
        .map_err(|e| e.to_string())?;
    let _ = runtime.mcp.tape.set(Arc::new(Captured(catalog)));
    runtime.reload();
    runtime.mcp.start(None).await;
    Ok(runtime)
}

fn bare(name: &str) -> &str {
    name.strip_prefix("mcp__")
        .and_then(|n| n.split_once("__"))
        .map_or(name, |(_, tool)| tool)
}

/// What a keyword `tool_search` for the question loads.
async fn loads(runtime: &Runtime, query: &str) -> Vec<String> {
    let registry = &runtime.registry;
    let Some(search) = registry.get("tool_search") else {
        return Vec::new();
    };
    let reply = run_tool(
        registry,
        &search,
        json!({ "query": query }),
        ToolContext::new("eval"),
    )
    .await;
    let output = reply.map(|r| r.output).unwrap_or_default();
    let first = output.lines().next().and_then(|l| l.strip_prefix(LOADED_PREFIX));
    first
        .into_iter()
        .flat_map(|l| l.split(", "))
        .map(|n| bare(n).to_owned())
        .collect()
}

/// The skills the prompt would suggest for the question.
pub fn suggested(runtime: &Runtime, question: &str) -> Vec<String> {
    let (skills, names) = (runtime.skills(), runtime.registry.names());
    let visible = available_skills(&skills, &names);
    let hits = suggest_skills(question, &visible).into_iter();
    hits.filter(|s| s.activation == Activation::Auto)
        .map(|s| s.name.clone())
        .collect()
}

pub struct Scored {
    pub case: Case,
    pub loaded: Vec<String>,
    pub suggested: Vec<String>,
}

impl Scored {
    /// None: the case says nothing about tools.
    pub fn tool_hit(&self) -> Option<bool> {
        Some(self.case.tools.as_ref()?.iter().any(|t| self.loaded.contains(t)))
    }

    pub fn skill_hit(&self) -> Option<bool> {
        let wanted = self.case.skills.as_ref().filter(|s| !s.is_empty())?;
        Some(wanted.iter().any(|s| self.suggested.contains(s)))
    }

    pub fn wrong_skills(&self) -> usize {
        let Some(wanted) = &self.case.skills else { return 0 };
        self.suggested.iter().filter(|s| !wanted.contains(s)).count()
    }

    pub fn line(&self) -> String {
        let list = |l: &[String]| {
            if l.is_empty() {
                "-".to_owned()
            } else {
                l.join(", ")
            }
        };
        let mark = |ok| if ok { "ok  " } else { "SAI " };
        let mut out = format!(
            "Q{} [{}] {}",
            self.case.id,
            self.case.split,
            ot_base::js::head(&self.case.q, 90)
        );
        if let (Some(hit), Some(tools)) = (self.tool_hit(), &self.case.tools) {
            out += &format!(
                "\n  tool  {} cần {} · nạp {}",
                mark(hit),
                tools.join("|"),
                list(&self.loaded)
            );
        }
        if let Some(skills) = &self.case.skills {
            out += &format!(
                "\n  skill {} cần {} · gợi ý {}",
                mark(self.is_good_on_skills()),
                list(skills),
                list(&self.suggested)
            );
        }
        out
    }

    fn is_good_on_skills(&self) -> bool {
        self.skill_hit() != Some(false) && self.wrong_skills() == 0
    }

    pub fn is_good(&self) -> bool {
        self.tool_hit() != Some(false) && self.is_good_on_skills()
    }
}

pub async fn evaluate(runtime: &Runtime) -> Result<Vec<Scored>, String> {
    let mut out = Vec::new();
    for case in cases()? {
        out.push(Scored {
            loaded: loads(runtime, &case.q).await,
            suggested: suggested(runtime, &case.q),
            case,
        });
    }
    Ok(out)
}

#[derive(Debug, Default)]
pub struct Summary {
    pub tool_cases: usize,
    pub tool_hits: usize,
    pub skill_cases: usize,
    pub skill_hits: usize,
    /// Cases where no skill fits, and those that still got a suggestion.
    pub negatives: usize,
    pub negatives_suggested: usize,
    pub suggestions: usize,
    pub wrong_suggestions: usize,
}

pub fn summarize<'a>(rows: impl IntoIterator<Item = &'a Scored>) -> Summary {
    let mut out = Summary::default();
    for row in rows {
        if let Some(hit) = row.tool_hit() {
            out.tool_cases += 1;
            out.tool_hits += usize::from(hit);
        }
        if let Some(hit) = row.skill_hit() {
            out.skill_cases += 1;
            out.skill_hits += usize::from(hit);
        }
        let Some(skills) = &row.case.skills else { continue };
        out.suggestions += row.suggested.len();
        out.wrong_suggestions += row.wrong_skills();
        if skills.is_empty() {
            out.negatives += 1;
            out.negatives_suggested += usize::from(!row.suggested.is_empty());
        }
    }
    out
}

impl Summary {
    pub fn line(&self) -> String {
        use crate::percent;
        format!(
            "tool đúng {} · skill đúng {} · gợi ý đúng {} · câu không cần skill mà vẫn gợi ý {}",
            percent(self.tool_hits, self.tool_cases),
            percent(self.skill_hits, self.skill_cases),
            percent(self.suggestions - self.wrong_suggestions, self.suggestions),
            percent(self.negatives_suggested, self.negatives)
        )
    }
}

/// One live question: the model must call a tool, and nothing runs.
pub struct Choice {
    pub name: String,
    pub want: BTreeSet<String>,
    system: String,
    prompt: String,
    tools: Vec<ToolDef>,
}

fn prompt_for(
    runtime: &Runtime,
    tier: Tier,
    tool: &str,
    question: &str,
    declared: &[String],
) -> Result<ot_core::prompt::assemble::Assembled, String> {
    let skills = runtime.skills();
    let input = Input {
        tier,
        tools: &[tool.to_owned()],
        skills: &skills,
        sticky: &[],
        investor_profile: None,
        constraints: None,
        unread: None,
        memory_instructions: None,
        memory_cards: false,
        memory_index: None,
        recalled: None,
        hook_context: &[],
        desk: None,
        off: &Ablations::default(),
        input: question,
        now: jiff::Timestamp::now(),
        live_clock: true,
        prev_clock: None,
        calendar: &runtime.harness.calendar,
        deferred_tools: &[],
        native_deferral: false,
        declared_tools: declared,
        mcp_instructions: &[],
        todos: &[],
        file_access: None,
        prev_file_access: None,
        role: Role::Main,
        agent_prompt: None,
        machine: false,
    };
    assemble(&input, &runtime.harness.prompts)
}

const NO_SKILL: &str = "no_skill";

/// Which skill the model picks. `catalog_only`: without the prompt's own suggestion.
pub fn skill_choices(
    runtime: &Runtime,
    cases: &[Case],
    tiers: &[Tier],
    catalog_only: bool,
) -> Result<Vec<Choice>, String> {
    let (skills, names) = (runtime.skills(), runtime.registry.names());
    let visible = available_skills(&skills, &names);
    let auto: Vec<&str> = visible
        .iter()
        .filter(|s| s.activation == Activation::Auto)
        .map(|s| s.name.as_str())
        .collect();
    let tool = |name: &str, about: &str, schema: Value| ToolDef {
        name: name.into(),
        description: about.into(),
        input_schema: schema,
        options: Default::default(),
    };
    let one_of = json!({ "type": "object", "properties": { "name": { "type": "string", "enum": auto } }, "required": ["name"] });
    let tools = vec![
        tool(
            "load_skill",
            "Select a catalog skill by name. Stub: no execution.",
            one_of,
        ),
        tool(
            NO_SKILL,
            "No catalog skill is appropriate for this question.",
            json!({ "type": "object", "properties": {} }),
        ),
    ];
    let mut declared: Vec<String> = names.into_iter().collect();
    declared.sort();
    let mut out = Vec::new();
    for case in cases {
        for tier in tiers {
            let made = prompt_for(runtime, *tier, "load_skill", &case.q, &declared)?;
            let reminders = made
                .reminders
                .into_iter()
                .filter(|r| !catalog_only || !r.starts_with("<goi_y_skill>"));
            let parts: Vec<String> = made
                .context
                .into_iter()
                .chain(reminders)
                .chain([case.q.clone()])
                .collect();
            out.push(Choice {
                name: format!("Q{}/{tier:?}", case.id),
                want: case.skills.iter().flatten().cloned().collect(),
                system: format!("{}\n\nRouting evaluation: choose skill(s) by calling load_skill; if none fits call no_skill. Do not answer the financial question or call any data tools.", made.system),
                prompt: parts.join("\n\n"),
                tools: tools.clone(),
            });
        }
    }
    Ok(out)
}

/// A question that names two tasks wants both kinds.
const AGENT_CASES: [(&str, &[&str]); 10] = [
    (
        "Dùng subagent soi chất lượng lợi nhuận và dòng tiền của HPG 8 quý gần nhất.",
        &["co-ban"],
    ),
    (
        "Giao cho một subagent định giá FPT bằng DCF và so với các công ty cùng ngành.",
        &["dinh-gia"],
    ),
    (
        "Nhờ subagent đọc kỹ thuật VNM trên khung ngày và tuần, kiểm tra phân kỳ RSI.",
        &["ky-thuat"],
    ),
    (
        "Cho một subagent gom tin tức ngành thép trong tháng qua, kèm ngày và nguồn từng tin.",
        &["tin-tuc"],
    ),
    (
        "Dùng subagent tra nhanh giá đóng cửa và khối lượng hôm nay của SSI.",
        &["tra-cuu"],
    ),
    (
        "Giao subagent nghiên cứu nhiều bước: ngành bán lẻ hưởng lợi gì từ việc giảm VAT, so MWG với PNJ.",
        &["nghien-cuu"],
    ),
    (
        "Chạy song song hai subagent: một xem sức khỏe tài chính MBB, một gom tin tức MBB tuần này.",
        &["co-ban", "tin-tuc"],
    ),
    (
        "Nhờ subagent kiểm tra lợi nhuận quý gần nhất của VIC có phải là tiền thật không.",
        &["co-ban"],
    ),
    ("Dùng subagent xem P/E và P/B hiện tại của ACB.", &["tra-cuu"]),
    (
        "Giao subagent đánh giá biên an toàn của DGC so với giá trị nội tại.",
        &["dinh-gia"],
    ),
];

/// Which kind of subagent the model picks, from the real tool's description.
pub fn agent_choices(runtime: &Runtime) -> Result<Vec<Choice>, String> {
    let def = runtime
        .registry
        .get("spawn_subagent")
        .ok_or("không có spawn_subagent")?;
    let tool = ToolDef {
        name: def.name.clone(),
        description: runtime.registry.description_of(&def),
        input_schema: runtime.registry.schema_for(&def, Default::default()),
        options: Default::default(),
    };
    let choice = |(i, (question, want)): (usize, &(&str, &[&str]))| {
        Ok(Choice {
            name: format!("s{}", i + 1),
            want: want.iter().map(|w| (*w).to_owned()).collect(),
            system: prompt_for(runtime, Tier::B, "spawn_subagent", "", &[])?.system,
            prompt: (*question).to_owned(),
            tools: vec![tool.clone()],
        })
    };
    AGENT_CASES.iter().enumerate().map(choice).collect()
}

/// What the calls picked: a skill's name, a subagent's type.
fn picked(name: &str, input: &str) -> String {
    let input: Value = serde_json::from_str(input).unwrap_or_default();
    match name {
        "load_skill" => input["name"].as_str().unwrap_or("?").to_owned(),
        "spawn_subagent" => input["subagent_type"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or("nghien-cuu")
            .to_owned(),
        other => other.to_owned(),
    }
}

/// One request each, never retried. Returns what to keep as evidence, and how many were wrong.
pub async fn choose(choices: Vec<Choice>, target: &Resolved, temperature: f64) -> (Vec<Value>, usize) {
    let (mut results, mut wrong) = (Vec::new(), 0);
    for choice in choices {
        let request = Request {
            messages: vec![
                Message::new(Speaker::System, ot_llm::Content::Text(choice.system)),
                Message::user(choice.prompt),
            ],
            tools: choice.tools,
            tool_choice: Some(ToolChoice::Required),
            max_output_tokens: Some(2048),
            temperature: Some(temperature),
            options: low_thinking(&target.target).unwrap_or_default(),
            ..Request::default()
        };
        let retry = RetryOptions {
            max_retries: Some(0),
            ..RetryOptions::default()
        };
        let reply = match target.model(None) {
            Ok(model) => {
                model
                    .generate(
                        &request,
                        &CancellationToken::new(),
                        &retry,
                        Some(Duration::from_secs(60)),
                    )
                    .await
            }
            Err(e) => Err(e),
        };
        let calls = reply.map(|r| {
            r.calls
                .iter()
                .map(|c| picked(&c.name, &c.input))
                .collect::<HashSet<_>>()
        });
        let (good, got) = match &calls {
            Ok(calls) if calls.len() == 1 && calls.contains(NO_SKILL) => {
                (choice.want.is_empty(), NO_SKILL.to_owned())
            }
            Ok(calls) => {
                let got: BTreeSet<String> = calls.iter().cloned().collect();
                (
                    !got.is_empty() && got == choice.want,
                    got.into_iter().collect::<Vec<_>>().join(", "),
                )
            }
            Err(e) => (false, describe_error(e)),
        };
        wrong += usize::from(!good);
        println!("{} {}: {got}", if good { "ok  " } else { "SAI " }, choice.name);
        results.push(json!({ "id": choice.name, "pass": good, "want": choice.want, "got": got }));
    }
    (results, wrong)
}
