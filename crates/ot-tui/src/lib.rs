//! The terminal interface.

mod app;
mod attention;
mod cache;
mod chat;
mod clipboard;
mod commands;
mod dialogs;
mod external;
mod home;
mod input;
mod notify;
mod panel;
mod prompt;
mod run;
mod screen;
mod session;
mod turn;
pub mod ui;
mod view;
mod work;

pub use screen::{Options, run};

#[cfg(test)]
mod tests;
