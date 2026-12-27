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
mod rail;
mod run;
mod screen;
mod session;
mod turn;
pub mod ui;
mod view;
mod work;

pub use screen::{Options, run};

/// Whether the colours of code blocks are in this build: how many pieces a small one has.
pub fn check_colours() -> usize {
    ui::highlight::Highlighter::default()
        .lines("ts", "const a = 1")
        .iter()
        .map(Vec::len)
        .sum()
}

#[cfg(test)]
mod tests;
