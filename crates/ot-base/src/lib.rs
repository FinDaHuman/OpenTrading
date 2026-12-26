//! The bottom layer: the data folder, JSON files shared with 0.7.0, locks, config and keys.
//! Everything here is synchronous; async callers go through `spawn_blocking`.

pub mod auth;
pub mod config;
pub mod js;
pub mod lock;
pub mod paths;
pub mod store;

pub use paths::Home;
