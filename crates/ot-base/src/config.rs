//! `config.json`. Kept as the JSON it is, with typed readers on top: the user edits this file by hand, so
//! a wrong value means the default for that setting, and keys this build does not know survive a save.

use crate::Home;
use crate::store::{Object, Privacy, StoreError, read_json, update_json};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config(Object);

/// Which memory runs. The removed file memory (`"file"`) reads as the notebook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryChoice {
    None,
    Notebook,
}

impl Config {
    /// The saved config; empty when there is none or it cannot be read.
    pub fn load(home: &Home) -> Self {
        read_json(&home.config_file()).map(Self::from).unwrap_or_default()
    }

    /// Changes config.json under its lock, from what is on disk by then, so two windows saving different
    /// settings both land. A file that exists but cannot be read is refused, never replaced.
    pub fn update(home: &Home, change: impl FnOnce(&mut Object)) -> Result<Self, StoreError> {
        update_json(&home.config_file(), Privacy::Normal, change).map(Self)
    }

    /// The value at a dotted path (`ui.scrollSpeed`).
    /// The whole file.
    pub fn raw(&self) -> &Object {
        &self.0
    }

    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut keys = path.split('.');
        let first = self.0.get(keys.next()?)?;
        keys.try_fold(first, |value, key| value.get(key))
    }
    pub fn str(&self, path: &str) -> Option<&str> {
        self.get(path)?.as_str()
    }
    pub fn number(&self, path: &str) -> Option<f64> {
        self.get(path)?.as_f64()
    }
    pub fn flag(&self, path: &str) -> Option<bool> {
        self.get(path)?.as_bool()
    }

    pub fn provider(&self) -> Option<&str> {
        self.str("provider")
    }
    pub fn model(&self) -> Option<&str> {
        self.str("model")
    }
    pub fn memory(&self) -> MemoryChoice {
        match self.str("memory.provider") {
            Some("notebook" | "file") => MemoryChoice::Notebook,
            _ => MemoryChoice::None,
        }
    }
    /// The suggestion-card switch: on unless set off.
    pub fn cards_switch(&self) -> bool {
        self.flag("memory.cards") != Some(false)
    }
    /// Suggestion cards run: the notebook is chosen and the switch is on.
    pub fn cards_enabled(&self) -> bool {
        self.memory() == MemoryChoice::Notebook && self.cards_switch()
    }
    /// A card that quotes the user word for word is saved at once. Off unless set.
    pub fn cards_auto_save(&self) -> bool {
        self.flag("memory.cardsAutoSave") == Some(true)
    }
    /// The shell sandbox: the `--sandbox` flag, or `shell.sandbox` in the file.
    pub fn shell_sandbox(&self, flag: bool) -> bool {
        flag || self.flag("shell.sandbox") == Some(true)
    }
}

impl From<Value> for Config {
    fn from(value: Value) -> Self {
        match value {
            Value::Object(object) => Self(object),
            _ => Self::default(),
        }
    }
}
