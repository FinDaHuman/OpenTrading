//! `desk_run`: the main agent starts a playbook. The approval card shows unless the request allowed runs and
//! the playbook was approved for good before. Without that it always shows, whatever the permission mode: the
//! model must not spend the day's quota on its own.

use super::approval::{Approvals, Decision, DeskRequest};
use super::engine::{Engine, Start};
use super::settings::{Settings, effort_levels};
use super::{Playbook, Size};
use crate::permission::mode::Mode;
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::config::Config;
use ot_base::paths::Home;
use ot_llm::catalog::CatalogStore;
use serde_json::{Value, json};
use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

pub const DESK_RUN: &str = "desk_run";

pub struct Deps {
    pub engine: Arc<Engine>,
    pub approvals: Arc<Approvals>,
    pub home: Home,
    pub catalog: CatalogStore,
    pub mode: Arc<dyn Fn() -> Mode + Send + Sync>,
}

struct DeskRun(Deps);

/// The playbook a call chose, exactly one key set, and its arguments.
fn chosen<'a>(
    playbooks: &'a [Arc<dyn Playbook>],
    input: &'a Value,
) -> Result<(&'a Arc<dyn Playbook>, &'a Value), String> {
    let mut set = playbooks
        .iter()
        .map(|p| (p, &input[p.meta().key()]))
        .filter(|(_, args)| !args.is_null());
    match (set.next(), set.next()) {
        (Some(one), None) => Ok(one),
        _ => {
            let keys: Vec<String> = playbooks.iter().map(|p| p.meta().key()).collect();
            Err(format!(
                "Fill exactly one playbook (one of: {}); each key holds that playbook's arguments.",
                keys.join(", ")
            ))
        }
    }
}

fn approved(config: &Config) -> Vec<String> {
    let list = config
        .get("desk.approved")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    list.filter_map(Value::as_str).map(str::to_owned).collect()
}

#[async_trait]
impl Tool for DeskRun {
    fn summarize(&self, input: &Value) -> Option<String> {
        let names = self
            .0
            .engine
            .playbooks()
            .iter()
            .map(|p| p.meta())
            .filter(|m| !input[m.key()].is_null());
        Some(format!(
            "{DESK_RUN}({})",
            names.map(|m| m.name).collect::<Vec<_>>().join(", ")
        ))
    }

    async fn prepare(
        &self,
        input: &Value,
        ctx: &ToolContext,
    ) -> Result<Option<Arc<dyn Any + Send + Sync>>, String> {
        let deps = &self.0;
        let config = Config::load(&deps.home);
        let settings = Settings::of(&config);
        let (playbook, args) = chosen(deps.engine.playbooks(), input)?;
        let meta = playbook.meta();
        // Checks the arguments too: bad ones go back to the model before anyone is asked.
        let estimates = Size::ALL
            .into_iter()
            .map(|size| Ok((size, deps.engine.estimate(meta.name, args, size)?)));
        let estimates = estimates.collect::<Result<Vec<_>, String>>()?;
        let size = input["size"]
            .as_str()
            .and_then(Size::parse)
            .unwrap_or(settings.size);
        let opted_in = ctx.caller.desk.is_some();
        if opted_in && approved(&config).iter().any(|name| name == meta.name) {
            return Ok(Some(Arc::new(Decision {
                run: true,
                size,
                effort: settings.effort,
                remember: false,
            })));
        }
        let model = settings.model.as_ref().and_then(|m| {
            let name = m.model.clone()?;
            Some(
                m.provider
                    .as_ref()
                    .map_or_else(|| name.clone(), |p| format!("{p} · {name}")),
            )
        });
        let request = DeskRequest {
            id: 0,
            playbook: meta.name.into(),
            description: meta.description.into(),
            phases: meta.phases.iter().map(|p| (*p).to_owned()).collect(),
            summary: super::sanitize::clean_label(&playbook.summarize(&playbook.parse(args)?), 80),
            args: args.clone(),
            size,
            effort: settings.effort,
            estimates,
            warn_requests: settings.warn_requests,
            max_requests: settings.max_requests,
            model: model.unwrap_or_else(|| "theo model của subagent".into()),
            levels: effort_levels(&config, &*deps.catalog.load().await),
            first_time: opted_in,
        };
        let mut decision = deps
            .approvals
            .ask(request, &ctx.cancel)
            .await
            .ok_or("Cancelled.")?;
        // ▸▸ with an allowed request asks once per playbook.
        decision.remember |= opted_in && decision.run && (deps.mode)() == Mode::Auto;
        Ok(Some(Arc::new(decision)))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let engine = &self.0.engine;
        let decision = ctx
            .prepared
            .as_ref()
            .and_then(|p| p.downcast_ref::<Decision>())
            .copied()
            .unwrap_or_default();
        let (playbook, args) = chosen(engine.playbooks(), &input)?;
        let name = playbook.meta().name;
        if !decision.run {
            return Ok(format!("The user did not allow playbook {name} to run. Answer the usual way or ask the user what they want.").into());
        }
        if decision.remember {
            Config::update(&self.0.home, |config| {
                let desk = config.entry("desk").or_insert_with(|| json!({}));
                if !desk["approved"].is_array() {
                    desk["approved"] = json!([]);
                }
                if let Some(list) = desk["approved"]
                    .as_array_mut()
                    .filter(|l| !l.iter().any(|n| n == name))
                {
                    list.push(name.into());
                }
            })
            .map_err(|e| e.to_string())?;
        }
        // Only a level the user changed on the card belongs to this run; an inherited one follows desk.effort.
        let inherited = Settings::of(&Config::load(&self.0.home)).effort;
        let start = Start {
            size: Some(decision.size),
            effort: decision.effort.filter(|e| Some(*e) != inherited),
        };
        let run = engine.start(name, args, start, ctx.caller.clone())?;
        let cost = engine.estimate(name, args, decision.size)?;
        Ok(format!(
            "Started ultradesk run {}: playbook {name}, size {} (~{} agents, ~{} requests).\nThe run is in the background; the result will arrive in <thong_bao_desk>. Now just tell the user briefly that the run is going (follow it with /desk); do not redo the run's work yourself.",
            run.id,
            decision.size.as_str(),
            cost.agents,
            cost.requests
        )
        .into())
    }
}

pub fn desk_run(deps: Deps) -> ToolDef {
    let list: Vec<String> = deps
        .engine
        .playbooks()
        .iter()
        .map(|p| format!("- {}: {}", p.meta().key(), p.meta().when_to_use))
        .collect();
    let about = format!(
        "Runs an ultradesk playbook: many research subagents on a fixed script (parallel gathering, cross-checking, synthesis), in the background; the result arrives later in <thong_bao_desk>.\nUse when the user turned ultradesk on (keyword, /desk on, a playbook command) or clearly asks for a large study that fits a playbook; the user approves before it runs.\nDo not use when a few tool calls can answer: a run costs far more requests.\nFill exactly one key, holding that playbook's arguments:\n{}",
        list.join("\n")
    );
    ToolDef {
        unlocked: true,
        timeout: Duration::ZERO,
        // Only a request that allows runs sees it, never tool_search.
        on_demand: true,
        ..ToolDef::new(DESK_RUN, about, tool_schema!("desk_run"), DeskRun(deps))
    }
}
