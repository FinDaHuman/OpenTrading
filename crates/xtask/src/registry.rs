//! What npm serves to users, as opposed to what `npm publish` accepted: a version can take minutes to appear.

use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

pub struct Registry {
    pub base: String,
    http: reqwest::Client,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            base: "https://registry.npmjs.org".into(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Wait {
    /// Also the version `npm i <name>` gives.
    pub latest: bool,
    pub most: Duration,
    pub every: Duration,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            latest: false,
            most: Duration::from_secs(20 * 60),
            every: Duration::from_secs(15),
        }
    }
}

impl Registry {
    async fn json(&self, path: &str) -> Result<Value, String> {
        // The document npm itself reads to find a version.
        let request = self
            .http
            .get(format!("{}/{path}", self.base))
            .header("accept", "application/vnd.npm.install-v1+json");
        let reply = request.send().await.map_err(|e| e.to_string())?;
        if !reply.status().is_success() {
            return Err(format!("package HTTP {}", reply.status().as_u16()));
        }
        reply.json().await.map_err(|e| e.to_string())
    }

    /// Why `npm i <name>@<version>` would not work now; none when it would.
    pub async fn missing(&self, name: &str, version: &str, latest: bool) -> Option<String> {
        let doc = match self.json(&name.replace('/', "%2f")).await {
            Ok(doc) => doc,
            Err(why) => return Some(why),
        };
        let Some(file) = doc["versions"][version]["dist"]["tarball"].as_str() else {
            return Some("version not listed".into());
        };
        let newest = doc["dist-tags"]["latest"].as_str().unwrap_or("nothing");
        if latest && newest != version {
            return Some(format!("latest is {newest}"));
        }
        match self.http.head(file).send().await {
            Ok(reply) if reply.status().is_success() => None,
            Ok(reply) => Some(format!("tarball HTTP {}", reply.status().as_u16())),
            Err(error) => Some(error.to_string()),
        }
    }

    pub async fn wait_for(&self, names: &[&str], version: &str, wait: Wait) -> Result<(), String> {
        let start = Instant::now();
        let mut left: Vec<&str> = names.to_vec();
        loop {
            let mut missing = Vec::new();
            for name in std::mem::take(&mut left) {
                match self.missing(name, version, wait.latest).await {
                    Some(why) => {
                        missing.push(format!("{name} ({why})"));
                        left.push(name);
                    }
                    None => println!("  on npm after {}s: {name}@{version}", start.elapsed().as_secs()),
                }
            }
            if left.is_empty() {
                return Ok(());
            }
            if start.elapsed() >= wait.most {
                return Err(format!(
                    "npm does not serve {version} after {}s: {}",
                    start.elapsed().as_secs(),
                    missing.join(", ")
                ));
            }
            tokio::time::sleep(wait.every).await;
        }
    }

    /// By the workflow's identity and not with a token; none when npm does not say.
    pub async fn by_trusted_publisher(&self, name: &str, version: &str) -> Option<bool> {
        let doc = self
            .json(&format!("{}/{version}", name.replace('/', "%2f")))
            .await
            .ok()?;
        Some(!doc["_npmUser"]["trustedPublisher"].is_null())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A registry that answers each document request with the next of these, the last one for good.
    async fn registry(docs: Vec<Value>) -> (Registry, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (seen, own) = (asked.clone(), base.clone());
        tokio::spawn(async move {
            let mut docs = docs.into_iter().peekable();
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    if socket.read_buf(&mut request).await.unwrap() == 0 {
                        break;
                    }
                }
                let line = String::from_utf8_lossy(&request)
                    .lines()
                    .next()
                    .unwrap()
                    .to_owned();
                let head = line.starts_with("HEAD");
                let doc = if head {
                    Value::Null
                } else if docs.len() > 1 {
                    docs.next().unwrap()
                } else {
                    docs.peek().unwrap().clone()
                };
                seen.lock().unwrap().push(line);
                let body = if head {
                    String::new()
                } else {
                    doc.to_string().replace("BASE", &own)
                };
                let status = if doc == json!(404) {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                let _ = socket
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        (
            Registry {
                base,
                ..Registry::default()
            },
            asked,
        )
    }

    fn doc(latest: &str) -> Value {
        json!({ "dist-tags": { "latest": latest }, "versions": { latest: { "dist": { "tarball": "BASE/x.tgz" } } }, "_npmUser": { "trustedPublisher": {} } })
    }

    #[tokio::test]
    async fn waits_until_it_is_served() {
        let quick = Wait {
            every: Duration::from_millis(5),
            ..Wait::default()
        };
        let (npm, asked) = registry(vec![json!(404), doc("0.7.0"), doc("0.8.0")]).await;
        npm.wait_for(&["@findahuman/opentrading"], "0.8.0", quick)
            .await
            .unwrap();
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 4);
        assert!(asked[0].contains("/@findahuman%2fopentrading ") && asked[3].starts_with("HEAD /x.tgz"));
        assert_eq!(npm.by_trusted_publisher("x", "0.8.0").await, Some(true));

        let (npm, _) = registry(vec![doc("0.9.0")]).await;
        assert_eq!(
            npm.missing("x", "0.8.0", false).await.as_deref(),
            Some("version not listed")
        );
        let late = Wait {
            most: Duration::ZERO,
            ..quick
        };
        let error = npm.wait_for(&["x"], "0.8.0", late).await.unwrap_err();
        assert!(error.contains("x (version not listed)"), "{error}");
    }
}
