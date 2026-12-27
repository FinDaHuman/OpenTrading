//! A folder's own `.opentrading/skills` and `.opentrading/agents` become part of the prompt, so a downloaded
//! repository could steer the agent: they load only after the user trusts that folder once. `.mcp.json` keeps
//! its stricter approval per server.

use crate::fs::paths::path_key;
use crate::time::iso_now;
use ot_base::paths::Home;
use ot_base::store::{Privacy, StoreError, read_json, update_json};
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What a folder would add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectExtras {
    /// `<cwd>/.opentrading`
    pub dir: PathBuf,
    pub skills: usize,
    pub agents: usize,
}

/// None when there is nothing to ask about: no skill or agent files, or `.opentrading` is OpenTrading's own
/// data folder (opened in the home folder).
pub fn project_extras(home: &Home, cwd: &Path) -> Option<ProjectExtras> {
    let dir = cwd.join(".opentrading");
    let real = dunce::canonicalize(&dir).ok()?;
    let own = dunce::canonicalize(home.dir()).unwrap_or_else(|_| home.dir().to_owned());
    if path_key(&real) == path_key(&own) {
        return None;
    }
    let entries = |name: &str| {
        fs::read_dir(dir.join(name))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
    };
    let skills = entries("skills").filter(|p| p.join("SKILL.md").is_file()).count();
    let agents = entries("agents")
        .filter(|p| p.extension().is_some_and(|e| e == "md") && !p.is_dir())
        .count();
    (skills + agents > 0).then_some(ProjectExtras { dir, skills, agents })
}

pub struct FolderTrust {
    file: PathBuf,
    /// Trusted for this run only.
    session: Mutex<HashSet<String>>,
}

fn key(cwd: &Path) -> String {
    path_key(&dunce::canonicalize(cwd).unwrap_or_else(|_| cwd.to_owned()))
}

impl FolderTrust {
    pub fn new(home: &Home) -> Self {
        Self {
            file: home.dir().join("folder-trust.json"),
            session: Mutex::default(),
        }
    }

    pub fn is_trusted(&self, cwd: &Path) -> bool {
        let key = key(cwd);
        let now = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&key);
        now || read_json(&self.file).is_some_and(|saved| saved[&key].is_object())
    }

    /// `remember: false` for folders too broad to vouch for once and for all (home, a drive root).
    pub fn trust(&self, cwd: &Path, remember: bool) -> Result<(), StoreError> {
        let key = key(cwd);
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone());
        if !remember {
            return Ok(());
        }
        let entry = json!({ "trustedAt": iso_now() });
        update_json(&self.file, Privacy::Normal, |data| {
            data.insert(key, entry);
        })
        .map(|_| ())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_asked_about_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().join("home"));
        let project = dir.path().join("du-an");
        fs::create_dir_all(project.join(".opentrading/agents")).unwrap();
        fs::create_dir_all(project.join(".opentrading/skills/a")).unwrap();
        assert_eq!(project_extras(&home, &project), None);
        fs::write(project.join(".opentrading/skills/a/SKILL.md"), "x").unwrap();
        fs::write(project.join(".opentrading/agents/b.md"), "x").unwrap();
        fs::write(project.join(".opentrading/agents/c.txt"), "x").unwrap();
        let extras = project_extras(&home, &project).unwrap();
        assert_eq!((extras.skills, extras.agents), (1, 1));
        assert_eq!(
            project_extras(&Home::new(project.join(".opentrading")), &project),
            None
        );

        let trust = FolderTrust::new(&home);
        trust.trust(dir.path(), false).unwrap();
        trust.trust(&project, true).unwrap();
        assert!(trust.is_trusted(dir.path()) && trust.is_trusted(&project));
        let next = FolderTrust::new(&home);
        assert!(!next.is_trusted(dir.path()) && next.is_trusted(&project));
    }
}
