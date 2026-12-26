//! What a running OpenTrading holds: the shared parts of every turn, the tools, the skills.

use crate::agent::{Harness, Turn};
use crate::ask::AskBroker;
use crate::bundle::Bundle;
use crate::folder_trust::{FolderTrust, project_extras};
use crate::prompt::assemble::Prompts;
use crate::prompt::clock::Calendar;
use crate::skills::loader::{Problem, load_skills, roots};
use crate::skills::schema::Skill;
use crate::tools::ToolRegistry;
use crate::tools::builtin::{
    SkillSource, ask_user, current_time, load_skill, read_result, todo_write, tool_search,
};
use ot_base::paths::Home;
use ot_llm::catalog::CatalogStore;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

pub struct Runtime {
    pub harness: Arc<Harness>,
    pub registry: Arc<ToolRegistry>,
    pub questions: Arc<AskBroker>,
    pub trust: FolderTrust,
    pub cwd: PathBuf,
    skills: SkillSource,
    bundle: Bundle,
}

impl Runtime {
    /// Loads nothing of the folder's own until [`Runtime::reload_skills`].
    pub fn open(home: Home, cwd: PathBuf) -> Result<Self, String> {
        let bundle = Bundle::open(&home).map_err(|e| format!("Không mở được dữ liệu kèm theo: {e}"))?;
        let harness = Harness {
            catalog: CatalogStore::new(&home),
            prompts: Prompts::shipped(bundle.prompts()),
            calendar: Calendar::load(&bundle.calendar())?,
            retry_scale: None,
            home,
        };
        let registry = Arc::new(ToolRegistry::default());
        let (skills, questions) = (SkillSource::default(), Arc::new(AskBroker::default()));
        let weak = || Arc::downgrade(&registry);
        for def in [
            current_time(),
            read_result(registry.results.clone()),
            todo_write(),
            ask_user(questions.clone()),
            load_skill(skills.clone(), weak()),
            tool_search(weak(), Arc::new(Vec::new), skills.clone()),
        ] {
            registry.register(def);
        }
        let trust = FolderTrust::new(&harness.home);
        Ok(Self {
            harness: Arc::new(harness),
            registry,
            questions,
            trust,
            cwd,
            skills,
            bundle,
        })
    }

    /// Whether the folder's own skills and agents may load: it has none, or the user trusted it.
    pub fn folder_trusted(&self) -> bool {
        project_extras(&self.harness.home, &self.cwd).is_none() || self.trust.is_trusted(&self.cwd)
    }

    pub fn reload_skills(&self) -> Vec<Problem> {
        let project = self.folder_trusted().then_some(self.cwd.as_path());
        let loaded = load_skills(&roots("skills", &self.harness.home, &self.bundle, project));
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(loaded.skills);
        loaded.problems
    }

    pub fn skills(&self) -> Arc<Vec<Skill>> {
        self.skills.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn turn(&self, input: impl Into<String>) -> Turn {
        let mut turn = Turn::new(self.harness.clone(), self.registry.clone(), input);
        turn.skills = self.skills();
        turn
    }
}
