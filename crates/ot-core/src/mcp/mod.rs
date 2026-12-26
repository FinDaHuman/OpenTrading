//! Connected MCP servers: their tools in the registry, their prompts, resources and instructions.

mod call;
mod connect;
mod manager;
mod resources;

pub use manager::{McpManager, Prompt, PromptArgument, ServerState, Status, Timing};
