//! Provider/model catalog from models.dev — the same source opencode uses. Cached on disk and refreshed
//! once an hour: a cache past that is still used at once while a fresh copy downloads in the background
//! (about 6 MB), so a start never waits on the network unless there is no cache at all.
//!
//! A long session stays current too: [`CatalogStore::load`] starts another background download once the
//! copy in memory is an hour old, and each new copy goes to the listeners.

use indexmap::IndexMap;
use ot_base::paths::Home;
use ot_base::store::{self, Privacy};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogModel {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// YYYY-MM-DD or YYYY-MM.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// How reasoning can be set: `{type:"effort",values}`, `{type:"toggle"}`, `{type:"budget_tokens"}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_options: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<Limit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modalities: Option<Modalities>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<ModelProvider>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<f64>,
    /// Some models accept less input than their context (GPT-5: 400k context, 272k input).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modalities {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Vec<String>>,
}

/// A model served through another SDK or address than its provider's other models.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelProvider {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogProvider {
    pub id: String,
    pub name: String,
    pub env: Vec<String>,
    /// The AI SDK package models.dev names: how we know which API the provider speaks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub npm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub models: IndexMap<String, CatalogModel>,
}

/// One entry of an unexpected shape is skipped, not a reason to lose the catalog.
fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<IndexMap<String, CatalogModel>, D::Error> {
    let raw = IndexMap::<String, Value>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .filter_map(|(id, model)| Some((id, serde_json::from_value(model).ok()?)))
        .collect())
}

pub type Catalog = IndexMap<String, Arc<CatalogProvider>>;

pub fn parse(value: &Value) -> Option<Catalog> {
    let object = value.as_object()?;
    Some(
        object
            .iter()
            .filter_map(|(id, p)| Some((id.clone(), Arc::new(CatalogProvider::deserialize(p).ok()?))))
            .collect(),
    )
}

/// A model that a new copy of the catalog has and the one before it had not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AddedModel {
    pub provider: String,
    pub model: String,
}

pub fn added_models(before: &Catalog, next: &Catalog) -> Vec<AddedModel> {
    let had =
        |provider: &str, model: &str| before.get(provider).is_some_and(|p| p.models.contains_key(model));
    next.iter()
        .flat_map(|(id, p)| p.models.keys().map(move |model| (id, model)))
        .filter(|(provider, model)| !had(provider, model))
        .map(|(provider, model)| AddedModel {
            provider: provider.clone(),
            model: model.clone(),
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct Refreshed {
    pub catalog: Arc<Catalog>,
    pub fetched_at: SystemTime,
    pub added: Vec<AddedModel>,
    pub changed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CatalogStatus {
    /// When the copy in use was downloaded (the cache file's time for a copy read from disk).
    pub fetched_at: Option<SystemTime>,
    pub refreshing: bool,
    /// Why the last download failed, until one succeeds.
    pub last_error: Option<String>,
}

type Listener = Arc<dyn Fn(&Arc<Catalog>, &[AddedModel]) + Send + Sync>;

const DEFAULT_URL: &str = "https://models.opencode.ai/api.json";
const TTL: Duration = Duration::from_secs(60 * 60);
/// After a failed background download, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(5 * 60);
const TIMEOUT: Duration = Duration::from_secs(15);

/// The catalog of one data folder. Clones share it.
#[derive(Clone)]
pub struct CatalogStore(Arc<Inner>);

struct Inner {
    file: PathBuf,
    url: String,
    state: Mutex<State>,
    /// Held during a download: a second caller waits for the first one's result.
    download: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    catalog: Option<Arc<Catalog>>,
    fetched_at: Option<SystemTime>,
    failed_at: Option<SystemTime>,
    last_error: Option<String>,
    refreshing: bool,
    /// Counts finished refreshes, so a waiter can tell its question was just answered.
    round: u64,
    listeners: Vec<Listener>,
}

fn age(since: SystemTime) -> Duration {
    since.elapsed().unwrap_or_default()
}

impl CatalogStore {
    pub fn new(home: &Home) -> Self {
        let url = std::env::var("OPENTRADING_MODELS_URL").unwrap_or_else(|_| DEFAULT_URL.into());
        Self::with_url(home, url)
    }

    pub fn with_url(home: &Home, url: impl Into<String>) -> Self {
        Self(Arc::new(Inner {
            file: home.catalog_cache_file(),
            url: url.into(),
            state: Mutex::default(),
            download: tokio::sync::Mutex::default(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The catalog to use now. Offline without a cache it is a short built-in list, and the next call
    /// tries the network again.
    pub async fn load(&self) -> Arc<Catalog> {
        if self.current().is_none() {
            if let Some((catalog, at)) = self.read_disk(None).await {
                let mut state = self.state();
                state.catalog.get_or_insert(catalog);
                state.fetched_at.get_or_insert(at);
            } else {
                return match self.refresh(true).await {
                    Ok(refreshed) => refreshed.catalog,
                    Err(_) => Arc::new(fallback()),
                };
            }
        }
        if self.due() {
            let store = self.clone();
            tokio::spawn(async move { store.refresh(false).await });
        }
        self.current().unwrap_or_else(|| Arc::new(fallback()))
    }

    /// The copy in use now, without waiting; none before the first one is read.
    pub fn current(&self) -> Option<Arc<Catalog>> {
        self.state().catalog.clone()
    }

    pub fn status(&self) -> CatalogStatus {
        let state = self.state();
        CatalogStatus {
            fetched_at: state.fetched_at,
            refreshing: state.refreshing,
            last_error: state.last_error.clone(),
        }
    }

    /// Called with each new copy of the catalog and the models it added.
    pub fn on_change(&self, listener: impl Fn(&Arc<Catalog>, &[AddedModel]) + Send + Sync + 'static) {
        self.state().listeners.push(Arc::new(listener));
    }

    /// Past the hour, nothing running, and not right after a failure.
    fn due(&self) -> bool {
        let state = self.state();
        !state.refreshing
            && state.fetched_at.is_some_and(|at| age(at) >= TTL)
            && state.failed_at.is_none_or(|at| age(at) >= RETRY)
    }

    /// Bring the catalog up to date. Without `force` nothing is downloaded while the copy in use is
    /// younger than an hour (a newer cache file another `ot` wrote is still picked up). Joins a
    /// download already running. The error says why there is no new copy.
    pub async fn refresh(&self, force: bool) -> Result<Refreshed, String> {
        let round = self.state().round;
        let _one = self.0.download.lock().await;
        {
            let state = self.state();
            // Someone else's refresh ended while we waited: its answer is ours.
            if state.round != round {
                return match (&state.last_error, &state.catalog, state.fetched_at) {
                    (None, Some(catalog), Some(fetched_at)) => Ok(Refreshed {
                        catalog: catalog.clone(),
                        fetched_at,
                        added: Vec::new(),
                        changed: false,
                    }),
                    (error, ..) => Err(error.clone().unwrap_or_else(|| NOT_LOADED.into())),
                };
            }
        }
        self.state().refreshing = true;
        let result = self.renew(force).await;
        let (listeners, result) = {
            let mut state = self.state();
            state.refreshing = false;
            state.round += 1;
            match &result {
                Ok(new) => {
                    state.failed_at = None;
                    state.last_error = None;
                    state.catalog = Some(new.catalog.clone());
                    state.fetched_at = Some(new.fetched_at);
                }
                Err(reason) => {
                    state.failed_at = Some(SystemTime::now());
                    state.last_error = Some(reason.clone());
                }
            }
            (state.listeners.clone(), result)
        };
        if let Ok(new) = &result
            && new.changed
        {
            listeners
                .iter()
                .for_each(|listener| listener(&new.catalog, &new.added));
        }
        result
    }

    async fn renew(&self, force: bool) -> Result<Refreshed, String> {
        let (before, fetched_at, failure) = {
            let state = self.state();
            let recent = state.failed_at.is_some_and(|at| age(at) < RETRY);
            (
                state.catalog.clone(),
                state.fetched_at,
                state.last_error.clone().filter(|_| recent),
            )
        };
        // Another `ot` may have downloaded since: its file is as good as a download, and free.
        let mut next = match fetched_at {
            Some(at) => self.read_disk(Some(at)).await,
            None => None,
        };
        if next.is_none() {
            if let (false, Some(catalog), Some(fetched_at)) = (force, &before, fetched_at)
                && age(fetched_at) < TTL
            {
                return Ok(Refreshed {
                    catalog: catalog.clone(),
                    fetched_at,
                    added: Vec::new(),
                    changed: false,
                });
            }
            // Right after a failure only a forced refresh tries again.
            if let (false, Some(_), Some(reason)) = (force, &before, failure) {
                return Err(reason);
            }
            next = Some(self.download().await?);
        }
        let (catalog, fetched_at) = next.ok_or(NOT_LOADED)?;
        let added = before
            .map(|before| added_models(&before, &catalog))
            .unwrap_or_default();
        Ok(Refreshed {
            catalog,
            fetched_at,
            added,
            changed: true,
        })
    }

    /// The cache file; with `newer_than`, only when it was written after that copy.
    async fn read_disk(&self, newer_than: Option<SystemTime>) -> Option<(Arc<Catalog>, SystemTime)> {
        let file = self.0.file.clone();
        let read = move || {
            let at = std::fs::metadata(&file).ok()?.modified().ok()?;
            // A second of slack: our own write lands just before fetched_at is taken.
            if newer_than.is_some_and(|since| at <= since + Duration::from_secs(1)) {
                return None;
            }
            Some((Arc::new(parse(&store::read_json(&file)?)?), at))
        };
        tokio::task::spawn_blocking(read).await.ok()?
    }

    async fn download(&self) -> Result<(Arc<Catalog>, SystemTime), String> {
        let why = |e: reqwest::Error| {
            if e.is_timeout() {
                "hết thời gian chờ models.dev"
            } else {
                "không kết nối được models.dev"
            }
            .to_owned()
        };
        let response = crate::client::http()
            .get(&self.0.url)
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(why)?;
        if !response.status().is_success() {
            return Err(format!("models.dev trả lỗi {}", response.status().as_u16()));
        }
        let bytes = response.bytes().await.map_err(why)?;
        let file = self.0.file.clone();
        let done = tokio::task::spawn_blocking(move || {
            let raw: Value = ot_base::js::parse_bytes(&bytes).ok()?;
            let catalog = parse(&raw)?;
            // A cache that cannot be written only costs the next start a download.
            let _ = store::write_json(&file, &raw, Privacy::Normal, || Ok(()));
            Some(catalog)
        });
        let catalog = done
            .await
            .ok()
            .flatten()
            .ok_or("models.dev trả dữ liệu không đúng dạng")?;
        Ok((Arc::new(catalog), SystemTime::now()))
    }
}

const NOT_LOADED: &str = "không tải được danh mục";

/// Used only when the catalog has never been fetched and the network is down.
fn fallback() -> Catalog {
    let provider = |id: &str, name: &str, env: &[&str], npm: &str, api: Option<&str>| {
        let provider = CatalogProvider {
            id: id.into(),
            name: name.into(),
            env: env.iter().map(|e| (*e).into()).collect(),
            npm: Some(npm.into()),
            api: api.map(Into::into),
            ..CatalogProvider::default()
        };
        (id.to_owned(), Arc::new(provider))
    };
    let google = ["GOOGLE_GENERATIVE_AI_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY"];
    let nvidia = Some("https://integrate.api.nvidia.com/v1");
    IndexMap::from([
        provider("groq", "Groq", &["GROQ_API_KEY"], "@ai-sdk/groq", None),
        provider("google", "Google", &google, "@ai-sdk/google", None),
        provider(
            "nvidia",
            "Nvidia",
            &["NVIDIA_API_KEY"],
            "@ai-sdk/openai-compatible",
            nvidia,
        ),
    ])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn added() {
        ot_golden::check_plain("core/catalog", "addedModels", |a| {
            json!(added_models(&parse(&a[0]).unwrap(), &parse(&a[1]).unwrap()))
        });
    }

    #[test]
    fn a_broken_entry_does_not_lose_the_rest() {
        let raw = json!({"p":{"id":"p","name":"P","models":{"a":{"id":"a","name":"A"},"b":{"id":7}}},"q":3});
        let catalog = parse(&raw).unwrap();
        assert_eq!(catalog["p"].models.keys().collect::<Vec<_>>(), ["a"]);
        assert_eq!(catalog.len(), 1);
    }

    /// Answers each connection with the next body; an empty body closes it without an answer.
    async fn serve(bodies: Vec<String>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api.json", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for body in bodies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let _ = socket.read(&mut [0; 2048]).await;
                if !body.is_empty() {
                    let len = body.len();
                    let head =
                        format!("HTTP/1.1 200 OK\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n");
                    socket
                        .write_all(format!("{head}{body}").as_bytes())
                        .await
                        .unwrap();
                }
            }
        });
        url
    }

    fn body(models: &[&str]) -> String {
        let models: serde_json::Map<String, Value> = models
            .iter()
            .map(|m| ((*m).into(), json!({"id":m,"name":m})))
            .collect();
        json!({"p":{"id":"p","name":"P","env":[],"models":models}}).to_string()
    }

    #[tokio::test]
    async fn downloads_once_then_reports_new_models() {
        let dir = tempfile::tempdir().unwrap();
        let url = serve(vec![body(&["a"]), body(&["a", "b"])]).await;
        let store = CatalogStore::with_url(&Home::new(dir.path()), url);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        store.on_change(move |_, added| log.lock().unwrap().push(added.len()));
        assert_eq!(store.load().await["p"].models.len(), 1);
        assert_eq!(store.load().await["p"].models.len(), 1);
        assert!(!store.refresh(false).await.unwrap().changed);
        let refreshed = store.refresh(true).await.unwrap();
        assert_eq!(refreshed.added[0].model, "b");
        assert_eq!(*seen.lock().unwrap(), [0, 1]);
        // A second process starts from the file.
        let other = CatalogStore::with_url(&Home::new(dir.path()), "http://127.0.0.1:1/");
        assert_eq!(other.load().await["p"].models.len(), 2);
    }

    #[tokio::test]
    async fn offline_without_a_cache() {
        let dir = tempfile::tempdir().unwrap();
        let url = serve(vec![String::new(), body(&["a"])]).await;
        let store = CatalogStore::with_url(&Home::new(dir.path()), url);
        assert!(store.load().await.contains_key("groq"));
        assert_eq!(
            store.status().last_error.as_deref(),
            Some("không kết nối được models.dev")
        );
        assert!(store.load().await.contains_key("p"));
        assert!(store.status().last_error.is_none());
    }

    #[tokio::test]
    async fn a_stale_copy_answers_while_the_new_one_comes() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        std::fs::create_dir_all(home.catalog_cache_file().parent().unwrap()).unwrap();
        std::fs::write(home.catalog_cache_file(), body(&["old"])).unwrap();
        let hours_ago = SystemTime::now() - Duration::from_secs(7200);
        std::fs::File::options()
            .write(true)
            .open(home.catalog_cache_file())
            .unwrap()
            .set_modified(hours_ago)
            .unwrap();
        let store = CatalogStore::with_url(&home, serve(vec![body(&["new"])]).await);
        assert!(store.load().await["p"].models.contains_key("old"));
        for _ in 0..200 {
            if store.current().unwrap()["p"].models.contains_key("new") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the background download never landed");
    }

    #[tokio::test]
    async fn another_process_has_downloaded_already() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        // One answer only: a second download would fail.
        let store = CatalogStore::with_url(&home, serve(vec![body(&["a"])]).await);
        store.load().await;
        std::fs::write(home.catalog_cache_file(), body(&["a", "b"])).unwrap();
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(home.catalog_cache_file())
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(store.refresh(false).await.unwrap().added[0].model, "b");
        // Offline: the copy stays, the reason is told, and asking again without force does not try again.
        assert!(store.refresh(true).await.is_err());
        assert_eq!(store.load().await["p"].models.len(), 2);
        assert!(store.status().last_error.is_some());
    }

    #[tokio::test]
    async fn two_callers_share_one_download() {
        let dir = tempfile::tempdir().unwrap();
        let store = CatalogStore::with_url(&Home::new(dir.path()), serve(vec![body(&["a"])]).await);
        let (one, two) = tokio::join!(store.refresh(true), store.refresh(true));
        assert!(one.is_ok() && two.is_ok());
    }
}
