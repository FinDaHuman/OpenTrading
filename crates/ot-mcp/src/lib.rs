//! The MCP client: which servers there are, how to reach them and sign in, and whether they may run. What
//! their tools become in a turn is `ot-core`'s part.

pub mod breaker;
mod callback;
pub mod catalog;
pub mod client;
pub mod config;
pub mod content;
pub mod errors;
mod http;
pub mod names;
pub mod oauth;
pub mod secrets;
mod sse;
mod stdio;
pub mod tape;
pub mod trust;

pub use callback::open_browser;
pub use client::{Client, Event};
pub use errors::Error;
pub use http::{Probe, probe};
pub use tape::Tape;
