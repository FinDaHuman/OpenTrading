//! The two native tools for the servers' resources.

use super::call::{Failure, compact_args, reply_of, worded};
use super::connect::list;
use super::manager::{McpManager, ServerState};
use crate::tools::def::{Reply, ServerRef, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::js;
use serde_json::{Value, json};
use std::sync::Weak;
use std::time::Duration;

const MAX_RESOURCES: usize = 1000;
const TIMEOUT: Duration = Duration::from_secs(60);

struct ListResources(Weak<McpManager>);
struct ReadResource(Weak<McpManager>);

pub fn resource_tools(manager: &Weak<McpManager>) -> [ToolDef; 2] {
    let lists = ToolDef::new(
        "list_mcp_resources",
        "Lists the resources (files, documents, data tables…) MCP servers provide: server, uri, name, description. Read the content with read_mcp_resource. Use when you need a server's documents rather than its tools.",
        json!({ "type": "object", "properties": { "server": { "type": "string", "description": "Server name; empty = every server" } } }),
        ListResources(manager.clone()),
    );
    let reads = ToolDef::new(
        "read_mcp_resource",
        "Reads one MCP resource by server and uri (from list_mcp_resources). Use when you need a listed resource's content.",
        json!({ "type": "object", "properties": { "server": { "type": "string" }, "uri": { "type": "string" } }, "required": ["server", "uri"] }),
        ReadResource(manager.clone()),
    );
    let source = Some("mcp:resources".to_owned());
    [
        ToolDef {
            source: source.clone(),
            ..lists
        },
        ToolDef {
            source,
            server_in_input: true,
            ..reads
        },
    ]
}

fn server_of(input: &Value) -> Option<&str> {
    input["server"].as_str().filter(|s| !s.is_empty())
}

#[async_trait]
impl Tool for ListResources {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "list_mcp_resources({})",
            server_of(input).unwrap_or_default()
        ))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let manager = self.0.upgrade().ok_or("MCP is not running.")?;
        let wanted = server_of(&input);
        let of = |s: &super::Status| {
            s.state == ServerState::Connected && s.resources && wanted.is_none_or(|w| w == s.name)
        };
        let servers: Vec<String> = manager
            .status()
            .iter()
            .filter(|s| of(s))
            .map(|s| s.name.clone())
            .collect();
        if let Some(server) = wanted.filter(|_| servers.is_empty()) {
            return Err(format!(
                "MCP server \"{server}\" has no resources or is not connected."
            ));
        }
        let mut out: Vec<Value> = Vec::new();
        for server in servers {
            let Some(live) = manager.live(&server) else {
                continue;
            };
            let (found, _) = list(&live, "resources", MAX_RESOURCES)
                .await
                .map_err(|e| worded(wanted, Failure::Raw(ot_mcp::Error::Other(e))))?;
            for resource in found.into_iter().take(MAX_RESOURCES - out.len()) {
                let mut line = json!({ "server": server, "uri": resource["uri"] });
                for key in ["name", "description", "mimeType"] {
                    if let Some(text) = resource[key].as_str() {
                        line[key] = text.into();
                    }
                }
                out.push(line);
            }
        }
        Ok(js::stringify_pretty(&out.into()).into())
    }
}

#[async_trait]
impl Tool for ReadResource {
    fn summarize(&self, input: &Value) -> Option<String> {
        let of = |key: &str| input[key].as_str().unwrap_or_default();
        Some(if input.is_object() {
            format!("read_mcp_resource({} {})", of("server"), of("uri"))
        } else {
            compact_args(input)
        })
    }

    // The address is free text sent to that server, like a tool's arguments: a server other than the data server
    // is reviewed in ▸▸.
    fn auto_review(&self, input: &Value) -> bool {
        self.server(input).is_none_or(|s| !s.trusted)
    }

    fn server(&self, input: &Value) -> Option<ServerRef> {
        self.0.upgrade()?.server_ref(server_of(input)?)
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let server = server_of(&input).unwrap_or_default();
        let live = self.0.upgrade().and_then(|m| m.live(server));
        let live = live.ok_or_else(|| format!("MCP server \"{server}\" is not connected. See /mcp."))?;
        let got = live
            .request("resources/read", json!({ "uri": input["uri"] }), TIMEOUT)
            .await;
        let got = got.map_err(|e| worded(Some(server), Failure::Raw(e)))?;
        let parts: Vec<Value> = got["contents"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| json!({ "type": "resource", "resource": c }))
            .collect();
        reply_of(&json!({ "content": parts }))
    }
}
