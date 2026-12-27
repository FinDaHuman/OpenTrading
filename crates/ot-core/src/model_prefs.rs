//! Favourite and recently used models: `~/.opentrading/model.json`, apart from config.json because the UI
//! writes it on every model switch.

use ot_base::paths::Home;
use ot_base::store::{Privacy, StoreError, read_json, update_json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

const MAX_RECENT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub provider: String,
    pub model: String,
}

/// Newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelPrefs {
    pub favorite: Vec<ModelRef>,
    pub recent: Vec<ModelRef>,
}

fn file(home: &Home) -> PathBuf {
    home.dir().join("model.json")
}

impl ModelPrefs {
    pub fn load(home: &Home) -> Self {
        let raw = read_json(&file(home)).unwrap_or_default();
        let list = |v: &Value| -> Vec<ModelRef> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| ModelRef::deserialize(r).ok())
                .collect()
        };
        let mut recent = list(&raw["recent"]);
        recent.truncate(MAX_RECENT);
        Self {
            favorite: list(&raw["favorite"]),
            recent,
        }
    }

    /// This copy is the whole truth, but a file that exists and cannot be read is not replaced.
    pub fn save(&self, home: &Home) -> Result<(), StoreError> {
        update_json(&file(home), Privacy::Normal, |data| {
            data.clear();
            data.insert("favorite".into(), json!(self.favorite));
            data.insert("recent".into(), json!(self.recent));
        })
        .map(|_| ())
    }

    /// `model` becomes the most recent one.
    pub fn use_model(&mut self, model: ModelRef) {
        self.recent.retain(|r| *r != model);
        self.recent.insert(0, model);
        self.recent.truncate(MAX_RECENT);
    }

    /// Adds `model` to the favourites, or takes it out.
    pub fn toggle_favorite(&mut self, model: ModelRef) {
        let before = self.favorite.len();
        self.favorite.retain(|r| *r != model);
        if self.favorite.len() == before {
            self.favorite.insert(0, model);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_saved() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let model = |i: usize| ModelRef {
            provider: "p".into(),
            model: format!("m{i}"),
        };
        let mut prefs = ModelPrefs::default();
        (0..12).chain([5]).for_each(|i| prefs.use_model(model(i)));
        prefs.toggle_favorite(model(1));
        prefs.toggle_favorite(model(2));
        prefs.toggle_favorite(model(1));
        prefs.save(&home).unwrap();
        let loaded = ModelPrefs::load(&home);
        assert_eq!(
            (&loaded, loaded.recent.len(), &loaded.recent[0]),
            (&prefs, 10, &model(5))
        );
        assert_eq!(loaded.favorite, [model(2)]);
        std::fs::write(file(&home), "{hỏng").unwrap();
        assert!(prefs.save(&home).is_err());
    }
}
