//! The user's data folder and the files in it.

use std::path::{Path, PathBuf};

/// The data folder (`~/.opentrading`, or `OPENTRADING_HOME`). Passed around explicitly, so tests never
/// touch the real one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home(PathBuf);

impl Home {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self(dir.into())
    }

    /// From the environment, as 0.7.0 resolves it.
    pub fn from_env() -> Self {
        match std::env::var_os("OPENTRADING_HOME") {
            Some(dir) => Self(dir.into()),
            None => Self(std::env::home_dir().unwrap_or_default().join(".opentrading")),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }
    pub fn auth_file(&self) -> PathBuf {
        self.0.join("auth.json")
    }
    pub fn config_file(&self) -> PathBuf {
        self.0.join("config.json")
    }
    pub fn catalog_cache_file(&self) -> PathBuf {
        self.0.join("cache").join("models.json")
    }
    pub fn sessions_dir(&self) -> PathBuf {
        self.0.join("sessions")
    }
    pub fn memory_file(&self) -> PathBuf {
        self.0.join("memory.db")
    }
}
