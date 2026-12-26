//! Everything between the agent and a model: which API a model speaks, what a request to it looks like,
//! and what comes back.

pub mod catalog;
pub mod client;
pub mod effort;
pub mod error;
pub mod message;
pub mod providers;
pub mod request;
pub mod requests;
pub mod retry;
pub mod routing;
pub mod sse;
pub mod tokens;
pub mod wire;

pub use catalog::{Catalog, CatalogModel, CatalogProvider};
pub use client::{EventStream, Model};
pub use error::ModelError;
pub use message::{Content, Message, Options, Part, Role, ToolOutput};
pub use request::{Event, FinishReason, Request, ToolChoice, ToolDef, Usage};

/// A provider and one of its models: what a request is sent to.
#[derive(Clone, Debug)]
pub struct Target {
    pub provider: std::sync::Arc<CatalogProvider>,
    pub model: String,
}

impl Target {
    pub fn info(&self) -> Option<&CatalogModel> {
        self.provider.models.get(&self.model)
    }
}
