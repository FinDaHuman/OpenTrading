//! `~/.opentrading/mcp-auth.json`, readable by the user only: everything secret about MCP. `env` holds values
//! for `${NAME}` in mcp.json, `oauth` each server's client registration and tokens, keyed by name and URL, so a
//! server whose URL changes starts clean instead of sending tokens to a new host.

use ot_base::paths::Home;
use ot_base::store::{Object, Privacy, read_json, update_json};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OAuthRecord {
    pub server_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_info: Option<Object>,
    /// The port the client was registered with: its redirect address must stay the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Object>,
    /// Milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

pub fn secrets_file(home: &Home) -> PathBuf {
    home.dir().join("mcp-auth.json")
}

pub fn oauth_key(name: &str, url: &str) -> String {
    format!("{name}|{}", &format!("{:x}", Sha256::digest(url))[..16])
}

fn section(home: &Home, key: &str) -> Object {
    let file = read_json(&secrets_file(home)).unwrap_or_default();
    file[key].as_object().cloned().unwrap_or_default()
}

fn update(home: &Home, key: &str, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let edit = |data: &mut Object| {
        let section = data.entry(key).or_insert_with(|| json!({}));
        if !section.is_object() {
            *section = json!({});
        }
        if let Some(section) = section.as_object_mut() {
            change(section);
        }
    };
    update_json(&secrets_file(home), Privacy::Secret, edit)
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Saved values, by name.
pub fn secret_vars(home: &Home) -> Vec<(String, String)> {
    let env = section(home, "env");
    env.into_iter()
        .filter_map(|(k, v)| Some((k, v.as_str()?.to_owned())))
        .collect()
}

/// What `${NAME}` stands for: the environment first, then what was saved.
pub fn variables(home: &Home) -> impl Fn(&str) -> Option<String> + use<> {
    let saved = secret_vars(home);
    move |name| {
        let own = std::env::var(name).ok().filter(|v| !v.is_empty());
        own.or_else(|| saved.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
    }
}

/// None removes it.
pub fn set_secret(home: &Home, name: &str, value: Option<&str>) -> Result<(), String> {
    update(home, "env", |env| match value {
        Some(value) => drop(env.insert(name.into(), value.into())),
        None => drop(env.shift_remove(name)),
    })
}

pub fn read_oauth(home: &Home, key: &str) -> Option<OAuthRecord> {
    serde_json::from_value(section(home, "oauth").get(key)?.clone()).ok()
}

pub fn write_oauth(home: &Home, key: &str, record: &OAuthRecord) -> Result<(), String> {
    let value = serde_json::to_value(record).map_err(|e| e.to_string())?;
    update(home, "oauth", |oauth| drop(oauth.insert(key.into(), value)))
}

/// Forgets a server's sign-in, whatever URL it was stored under.
pub fn clear_oauth(home: &Home, name: &str) -> Result<(), String> {
    let mine = format!("{name}|");
    if !section(home, "oauth").keys().any(|k| k.starts_with(&mine)) {
        return Ok(());
    }
    update(home, "oauth", |oauth| {
        oauth.retain(|key, _| !key.starts_with(&mine))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/mcp/secrets", "oauthKey", |a| {
            oauth_key(a[0].as_str().unwrap(), a[1].as_str().unwrap()).into()
        });
        let old = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/home-0.7.0");
        assert_eq!(
            secret_vars(&Home::new(old)),
            [("DATA_TOKEN".to_owned(), "golden-secret".to_owned())]
        );
    }

    #[test]
    fn kept_apart_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        set_secret(&home, "OT_TEST_A", Some("1")).unwrap();
        let record = OAuthRecord {
            server_url: "https://x".into(),
            expires_at: Some(5),
            ..OAuthRecord::default()
        };
        for name in ["a", "ab"] {
            write_oauth(&home, &oauth_key(name, "https://x"), &record).unwrap();
        }
        assert_eq!(variables(&home)("OT_TEST_A").as_deref(), Some("1"));
        clear_oauth(&home, "a").unwrap();
        assert_eq!(read_oauth(&home, &oauth_key("a", "https://x")), None);
        assert_eq!(read_oauth(&home, &oauth_key("ab", "https://x")), Some(record));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(secrets_file(&home))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
