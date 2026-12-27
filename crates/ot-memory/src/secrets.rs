//! Shapes of secrets the store refuses to keep: only high-confidence ones (a fixed prefix plus a long tail),
//! so ordinary notes are never blocked. Numbers and prices are not checked here on purpose: a pattern cannot
//! tell a user's own target from market data.

use ot_base::{look, re};

pub fn looks_like_secret(text: &str) -> bool {
    // Not in the middle of a word ("task-…", "risk-…"). In order: Anthropic, OpenAI and OpenRouter, Groq,
    // Google, xAI, NVIDIA, Tavily, GitHub classic and fine-grained tokens, AWS access key ids.
    let token = look!(concat!(
        r"(?<![A-Za-z0-9_-])(?:sk-ant-[A-Za-z0-9_-]{20,}|sk-(?:proj-|or-v1-)?[A-Za-z0-9_-]{20,}",
        r"|gsk_[A-Za-z0-9]{20,}|AIza[0-9A-Za-z_-]{35}|xai-[A-Za-z0-9]{20,}|nvapi-[A-Za-z0-9_-]{20,}",
        r"|tvly-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,}",
        r"|AKIA[0-9A-Z]{16}(?![0-9A-Z]))"
    ));
    re!("-----BEGIN [A-Z ]*PRIVATE KEY-----").is_match(text) || token.is_match(text)
}
