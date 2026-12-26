//! What the next turn would send, for /context. Works before a model is configured (assumes tier B), so
//! prompt writers can check their layers.

use super::offer;
use super::prepare::{Layout, Turn, TurnError, lay_out};
use crate::context_report::{
    Breakdown, McpDetail, Section, WireInput, breakdown, group_tools, mcp_detail, tool_text, wire_sections,
};
use crate::memory::binding::bind_lenient;
use crate::prompt::assemble::{LayerReport, ToolGroup};
use crate::prompt::budget::Tier;
use crate::tools::loaded::loaded_tools;
use std::collections::HashSet;

pub struct Preview {
    pub report: Vec<LayerReport>,
    /// The request in send order.
    pub sections: Vec<Section>,
    /// Anthropic caches the tool definitions ahead of the system prompt.
    pub tools_first: bool,
    pub history: Breakdown,
    pub mcp: Vec<McpDetail>,
    /// Tools sent by name only, by server.
    pub deferred: Vec<ToolGroup>,
    /// Deferred tools the conversation has loaded.
    pub loaded: Vec<String>,
    /// Tools left out by the per-request cap, by source.
    pub hidden: Vec<(String, usize)>,
    pub tier: Tier,
    pub model: String,
    /// Sources the next turn could not read: it would be held.
    pub unreadable: Vec<String>,
}

pub async fn preview(turn: &Turn) -> Result<Preview, TurnError> {
    let resolved = turn.resolve().await.ok();
    let target = resolved.as_ref().map(|r| &r.target);
    let harness = &turn.harness;
    let (bound, unreadable) = bind_lenient(&harness.home, turn.role, turn.constraints.as_deref()).await;
    let Layout {
        tier,
        built,
        plan,
        assembled,
    } = lay_out(turn, target, &bound, None).await?;
    let built = built.unwrap_or_default();
    let history = &turn.history;
    let loaded: HashSet<String> = loaded_tools(history).into_iter().collect();
    let waiting = |name: &String| built.deferred.contains(name);
    // Under native deferral the deferred tools are sent too but take no context until something loads them.
    let offered = plan.send_order(&built, history, None);
    let offered = offered.iter().filter(|name| !(built.native && waiting(name)));
    let texts = offered.filter_map(|name| {
        let (def, declared) = built.tools.get(name)?;
        Some((
            def.source.clone(),
            tool_text(name, &declared.description, &declared.input_schema),
        ))
    });
    let groups = group_tools(texts);
    // What the next turn adds once the message is typed.
    let hints = built.names.iter().any(|n| n == "load_skill") && !turn.off.has("skill-hints");
    let pending: Vec<&str> = turn
        .memory
        .iter()
        .map(|_| "memory_lien_quan")
        .chain(hints.then_some("goi_y_skill"))
        .collect();
    let tools_first = target.is_some_and(offer::marks_cache);
    let sections = wire_sections(&WireInput {
        report: &assembled.report,
        blocks: &assembled.blocks,
        tools_first,
        groups: &groups,
        history,
        pending: &pending,
    });
    // Native deferral declares every deferred tool, loaded or not: loaded is what history referenced.
    let deferred: Vec<String> = built
        .deferred
        .iter()
        .filter(|n| !loaded.contains(*n))
        .cloned()
        .collect();
    let was_loaded = |name: &&String| loaded.contains(*name) && built.deferrable.contains(name);
    Ok(Preview {
        sections,
        tools_first,
        history: breakdown(history),
        mcp: mcp_detail(&turn.server_instructions),
        deferred: offer::deferred_by_server(&turn.registry, &deferred),
        loaded: built.tools.keys().filter(was_loaded).cloned().collect(),
        hidden: built.hidden.clone(),
        tier,
        model: target.map_or_else(
            || "chưa chọn model (giả định hạng B)".into(),
            |t| format!("{} · {}", t.provider.name, t.model),
        ),
        unreadable,
        report: assembled.report,
    })
}
