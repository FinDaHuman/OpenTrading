//! `web_fetch` and `web_search`.

mod convert;
mod domains;
mod fetch;
mod hosted;
mod markdown;
mod net;
mod search;
mod side;

pub use fetch::web_fetch;
pub use search::web_search;
pub use side::ModelCall;

use crate::agent::Harness;
use net::{Http, Network};
use side::Side;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

type Env = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// What both tools share.
pub struct Web {
    harness: Arc<Harness>,
    http: Box<dyn Http>,
    side: Side,
    env: Env,
    pages: Recent<fetch::Page>,
    searches: Recent<String>,
}

impl Web {
    pub fn new(harness: Arc<Harness>) -> Arc<Self> {
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self::with(harness, Box::new(Network::default()), Box::new(env))
    }

    fn with(harness: Arc<Harness>, http: Box<dyn Http>, env: Env) -> Arc<Self> {
        Arc::new(Self {
            harness,
            http,
            side: Side::default(),
            env,
            pages: Recent::new(Duration::from_secs(15 * 60), 50 * 1024 * 1024),
            searches: Recent::new(Duration::from_secs(5 * 60), 2 * 1024 * 1024),
        })
    }

    /// The last call of the web model and how long it took: /config hints at a faster model.
    pub fn last_model_call(&self) -> Option<ModelCall> {
        self.side.last_call()
    }
}

struct Entry<T> {
    at: Instant,
    key: String,
    size: usize,
    value: T,
}

/// A small cache: entries leave after a while, or when newer ones need the room.
struct Recent<T> {
    ttl: Duration,
    max: usize,
    entries: Mutex<VecDeque<Entry<T>>>,
}

impl<T: Clone> Recent<T> {
    fn new(ttl: Duration, max: usize) -> Self {
        Self {
            ttl,
            max,
            entries: Mutex::default(),
        }
    }

    fn get(&self, key: &str) -> Option<T> {
        let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries
            .iter()
            .find(|e| e.key == key && e.at.elapsed() < self.ttl)
            .map(|e| e.value.clone())
    }

    fn put(&self, key: &str, value: T, size: usize) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|e| e.key != key && e.at.elapsed() < self.ttl);
        entries.push_back(Entry {
            at: Instant::now(),
            key: key.into(),
            size,
            value,
        });
        while entries.iter().map(|e| e.size).sum::<usize>() > self.max {
            entries.pop_front();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod testing {
    use super::net::{Answer, Call};
    use super::*;
    use crate::prompt::assemble::Prompts;
    use crate::prompt::clock::Calendar;
    use async_trait::async_trait;
    use ot_base::paths::Home;
    use ot_llm::catalog::CatalogStore;
    use serde_json::json;
    use std::net::IpAddr;

    type Serve = Box<dyn Fn(&Call) -> (Duration, Result<Answer, String>) + Send + Sync>;

    /// The network, played by a function.
    pub struct Fake {
        pub serve: Serve,
        pub sent: Arc<Mutex<Vec<Call>>>,
    }

    #[async_trait]
    impl Http for Fake {
        async fn resolve(&self, host: &str) -> Option<Vec<IpAddr>> {
            let address = if host.starts_with("noi-bo") {
                "10.0.0.5"
            } else {
                "93.184.216.34"
            };
            Some(vec![address.parse().unwrap()])
        }

        async fn send(&self, call: Call) -> Result<Answer, String> {
            let (wait, answer) = (self.serve)(&call);
            self.sent.lock().unwrap().push(call);
            tokio::time::sleep(wait).await;
            answer
        }
    }

    pub fn answer(status: u16, kind: &str, body: impl Into<Vec<u8>>) -> Answer {
        Answer {
            status,
            headers: vec![("content-type".into(), kind.into())],
            body: body.into(),
        }
    }

    pub struct Bench {
        pub web: Arc<Web>,
        pub sent: Arc<Mutex<Vec<Call>>>,
        pub home: Home,
        pub harness: Arc<Harness>,
        _dir: tempfile::TempDir,
    }

    /// `model`: the address of a mock provider; without one no model is set up.
    pub fn bench(
        model: Option<&str>,
        keys: &'static [&'static str],
        serve: impl Fn(&Call) -> (Duration, Result<Answer, String>) + Send + Sync + 'static,
    ) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        if let Some(url) = model {
            std::fs::create_dir_all(home.catalog_cache_file().parent().unwrap()).unwrap();
            let catalog = json!({ "google": { "id": "google", "name": "Google", "env": [], "npm": "@ai-sdk/google", "api": url,
                "models": { "gemini-x": { "id": "gemini-x", "name": "x" } } } });
            std::fs::write(home.catalog_cache_file(), catalog.to_string()).unwrap();
            std::fs::write(
                home.auth_file(),
                json!({ "google": { "type": "api", "key": "bi-mat" } }).to_string(),
            )
            .unwrap();
            std::fs::write(
                home.config_file(),
                json!({ "provider": "google", "model": "gemini-x" }).to_string(),
            )
            .unwrap();
        }
        let bundle = crate::bundle::Bundle::open(&home).unwrap();
        let harness = Arc::new(Harness {
            catalog: CatalogStore::new(&home),
            prompts: Prompts::shipped(bundle.prompts()),
            calendar: Calendar::load(&bundle.calendar()).unwrap(),
            retry_scale: Some(0.0),
            home: home.clone(),
        });
        let sent = Arc::new(Mutex::new(Vec::new()));
        let http = Fake {
            serve: Box::new(serve),
            sent: sent.clone(),
        };
        let env = move |name: &str| keys.contains(&name).then(|| "key".to_owned());
        Bench {
            web: Web::with(harness.clone(), Box::new(http), Box::new(env)),
            sent,
            home,
            harness,
            _dir: dir,
        }
    }

    #[test]
    fn a_cache_makes_room_and_forgets() {
        let cache = Recent::new(Duration::from_secs(60), 10);
        cache.put("a", 1, 6);
        cache.put("a", 2, 6);
        assert_eq!(cache.get("a"), Some(2));
        cache.put("b", 3, 6);
        assert_eq!((cache.get("a"), cache.get("b")), (None, Some(3)));
        assert_eq!(Recent::new(Duration::ZERO, 10).tap("a"), None);
    }

    impl Recent<i32> {
        fn tap(self, key: &str) -> Option<i32> {
            self.put(key, 1, 1);
            self.get(key)
        }
    }
}
