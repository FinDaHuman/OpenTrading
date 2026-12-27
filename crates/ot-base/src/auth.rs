//! `auth.json`: API keys by provider id, as `{ "groq": { "type": "api", "key": "…" } }`.

use crate::Home;
use crate::store::{Privacy, StoreError, read_json, update_json};
use serde_json::json;

/// The key saved for a provider.
pub fn stored_key(home: &Home, provider: &str) -> Option<String> {
    let file = read_json(&home.auth_file())?;
    file.get(provider)?
        .get("key")?
        .as_str()
        .filter(|k| !k.is_empty())
        .map(str::to_owned)
}

/// The saved key, else the first of the provider's environment variables that is set.
pub fn key(home: &Home, provider: &str, env: &[String]) -> Option<String> {
    stored_key(home, provider).or_else(|| {
        env.iter()
            .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
    })
}

pub fn set_key(home: &Home, provider: &str, key: &str) -> Result<(), StoreError> {
    let entry = json!({ "type": "api", "key": key.trim() });
    update_json(&home.auth_file(), Privacy::Secret, |file| {
        file.insert(provider.to_owned(), entry);
    })
    .map(drop)
}

/// Provider ids with a saved key, in the order they were saved.
pub fn stored_providers(home: &Home) -> Vec<String> {
    let Some(file) = read_json(&home.auth_file()) else {
        return Vec::new();
    };
    let has_key = |v: &serde_json::Value| {
        v.get("key")
            .and_then(|k| k.as_str())
            .is_some_and(|k| !k.is_empty())
    };
    file.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| has_key(v))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Enough of a key to recognise it: `gsk_…abcd`.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 10 {
        return "•".repeat(chars.len());
    }
    let (start, end) = (&chars[..4], &chars[chars.len() - 4..]);
    format!(
        "{}…{}",
        start.iter().collect::<String>(),
        end.iter().collect::<String>()
    )
}
