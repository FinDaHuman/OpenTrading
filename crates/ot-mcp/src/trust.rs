//! A `.mcp.json` inside a repository can make us run any command, so a project's servers need the user's
//! approval once. It is bound to the project's path, the server's name and what it runs: editing the command
//! or the URL asks again.

use crate::config::{Kind, OAuth, ServerConfig};
use jiff::Timestamp;
use ot_base::js;
use ot_base::paths::Home;
use ot_base::store::{Privacy, read_json, update_json};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn sorted(map: &indexmap::IndexMap<String, String>) -> Value {
    let mut pairs: Vec<(&String, &String)> = map.iter().collect();
    pairs.sort_by(|a, b| js::locale_compare(a.0, b.0));
    json!(pairs)
}

/// Everything that decides what code runs and what is sent where, before variables are filled in: a new value
/// of a secret does not ask again, another secret in a header does. Rules of 0.7.0 rest on these hashes.
pub fn fingerprint(config: &ServerConfig) -> String {
    let what = match &config.kind {
        Kind::Remote(r) => {
            let oauth = match &r.oauth {
                OAuth::Auto => Value::Null,
                OAuth::Off => false.into(),
                OAuth::With(o) => {
                    let mut out = Map::new();
                    let texts = [
                        ("clientId", &o.client_id),
                        ("clientSecret", &o.client_secret),
                        ("scope", &o.scope),
                    ];
                    out.extend(
                        texts
                            .into_iter()
                            .filter_map(|(k, v)| Some((k.to_owned(), v.as_deref()?.into()))),
                    );
                    out.extend(o.callback_port.map(|p| ("callbackPort".to_owned(), p.into())));
                    out.into()
                }
            };
            json!({ "type": if r.sse { "sse" } else { "http" }, "url": r.url, "headers": sorted(&r.headers), "oauth": oauth })
        }
        Kind::Stdio(s) => {
            json!({ "command": s.command, "args": s.args, "cwd": s.cwd, "env": sorted(&s.env) })
        }
    };
    format!("{:x}", Sha256::digest(js::stringify(&what)))[..16].to_owned()
}

pub fn trust_key(cwd: &Path, name: &str, config: &ServerConfig) -> String {
    format!("{}::{name}::{}", cwd.display(), fingerprint(config))
}

#[derive(Clone)]
pub struct TrustStore(PathBuf);

impl TrustStore {
    pub fn new(home: &Home) -> Self {
        Self(home.dir().join("mcp-trust.json"))
    }

    pub fn is_trusted(&self, key: &str) -> bool {
        read_json(&self.0).is_some_and(|data| data[key].is_object())
    }

    pub fn trust(&self, key: &str) -> Result<(), String> {
        let at = json!({ "approvedAt": Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string() });
        update_json(&self.0, Privacy::Normal, |data| drop(data.insert(key.into(), at)))
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/mcp/trust";
        check_plain(module, "fingerprint", |a| {
            fingerprint(&ServerConfig::parse(&a[0]).unwrap()).into()
        });
        #[cfg(unix)]
        check_plain(module, "trustKey", |a| {
            trust_key(
                Path::new(a[0].as_str().unwrap()),
                a[1].as_str().unwrap(),
                &ServerConfig::parse(&a[2]).unwrap(),
            )
            .into()
        });
    }

    #[test]
    fn an_approval_covers_what_was_approved() {
        let dir = tempfile::tempdir().unwrap();
        let store = TrustStore::new(&Home::new(dir.path()));
        let key = |env: &str| {
            trust_key(
                dir.path(),
                "s",
                &ServerConfig::parse(&json!({ "command": "x", "env": { "A": env } })).unwrap(),
            )
        };
        assert!(!store.is_trusted(&key("1")));
        store.trust(&key("1")).unwrap();
        assert!(store.is_trusted(&key("1")) && !store.is_trusted(&key("2")));
    }
}
