//! Finds skills on disk.

use super::schema::{Skill, Source, parse_skill};
use crate::bundle::Bundle;
use indexmap::IndexMap;
use ot_base::js::locale_compare;
use ot_base::paths::Home;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Root {
    pub dir: PathBuf,
    pub source: Source,
}

/// Highest precedence first: project overrides user overrides bundled (same name). `kind`: `skills` or
/// `agents`. `project`: the opened folder, unless it is not trusted.
pub fn roots(kind: &str, home: &Home, bundle: &Bundle, project: Option<&Path>) -> Vec<Root> {
    let project = project.map(|dir| Root {
        dir: dir.join(".opentrading").join(kind),
        source: Source::Project,
    });
    project
        .into_iter()
        .chain([
            Root {
                dir: home.dir().join(kind),
                source: Source::User,
            },
            Root {
                dir: bundle.root().join(kind),
                source: Source::Bundled,
            },
        ])
        .collect()
}

/// A file that was found but could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub file: PathBuf,
    pub source: Source,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct SkillSet {
    pub skills: Vec<Skill>,
    pub problems: Vec<Problem>,
}

/// Loads every `<root>/<name>/SKILL.md`. Broken files are reported, never fatal.
pub fn load_skills(roots: &[Root]) -> SkillSet {
    let mut found: IndexMap<String, Skill> = IndexMap::new();
    let mut seen = HashSet::new();
    let mut problems = Vec::new();
    for root in roots {
        let mut names: Vec<String> = fs::read_dir(&root.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort_by(|a, b| locale_compare(a, b));
        for name in names {
            let dir = root.dir.join(&name);
            let file = dir.join("SKILL.md");
            // The same directory reached twice (symlink, overlapping roots) loads once.
            if !file.is_file() || !seen.insert(fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone())) {
                continue;
            }
            let read = fs::read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    let skill = parse_skill(&text)?;
                    if skill.name == name {
                        Ok(Skill {
                            dir,
                            source: root.source,
                            ..skill
                        })
                    } else {
                        Err(format!(
                            "name \"{}\" phải trùng tên thư mục \"{name}\"",
                            skill.name
                        ))
                    }
                });
            match read {
                Ok(skill) => _ = found.entry(skill.name.clone()).or_insert(skill),
                Err(error) => problems.push(Problem {
                    file,
                    source: root.source,
                    error,
                }),
            }
        }
    }
    let mut skills: Vec<Skill> = found.into_values().collect();
    skills.sort_by(|a, b| locale_compare(&a.name, &b.name));
    SkillSet { skills, problems }
}

/// Reads a supporting file inside a skill's folder; refuses paths that escape it.
pub fn read_skill_file(skill: &Skill, relative: &str) -> Result<String, String> {
    let inside = Path::new(relative)
        .components()
        .try_fold(0i32, |depth, part| match part {
            Component::Normal(_) => Some(depth + 1),
            Component::CurDir => Some(depth),
            Component::ParentDir if depth > 0 => Some(depth - 1),
            _ => None,
        });
    if inside.is_none_or(|depth| depth == 0) {
        return Err(format!(
            "The path \"{relative}\" is outside the folder of skill {}.",
            skill.name
        ));
    }
    fs::read_to_string(skill.dir.join(relative))
        .map_err(|_| format!("No file \"{relative}\" in skill {}.", skill.name))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn write(root: &Path, name: &str, text: &str) {
        fs::create_dir_all(root.join(name)).unwrap();
        fs::write(root.join(name).join("SKILL.md"), text).unwrap();
    }

    #[test]
    fn project_over_user_over_bundled_and_broken_files_are_told() {
        let dir = tempfile::tempdir().unwrap();
        let (home, bundle) = (
            Home::new(dir.path().join("home")),
            Bundle::at(dir.path().join("bundle")),
        );
        let project = dir.path().join("work");
        let skill = |name: &str, body: &str| format!("---\nname: {name}\ndescription: d\n---\n{body}");
        write(&bundle.skills(), "a", &skill("a", "bundled"));
        write(&bundle.skills(), "b", &skill("b", "bundled"));
        write(&home.dir().join("skills"), "a", &skill("a", "user"));
        write(&project.join(".opentrading/skills"), "a", &skill("a", "project"));
        write(&project.join(".opentrading/skills"), "x", &skill("y", ""));
        let bodies = |project: Option<&Path>| {
            let set = load_skills(&roots("skills", &home, &bundle, project));
            let bodies: Vec<String> = set.skills.iter().map(|s| s.body.clone()).collect();
            (bodies, set.problems)
        };
        let (skills, problems) = bodies(Some(&project));
        assert_eq!(skills, ["project", "bundled"]);
        assert_eq!(problems[0].error, "name \"y\" phải trùng tên thư mục \"x\"");
        // A folder that is not trusted brings none of its own.
        assert_eq!(bodies(None).0, ["user", "bundled"]);
    }

    #[test]
    fn every_bundled_skill_loads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
        let count = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.path().join("SKILL.md").is_file())
            .count();
        let set = load_skills(&[Root {
            dir: root,
            source: Source::Bundled,
        }]);
        assert_eq!((set.skills.len(), set.problems), (count, vec![]));
    }

    #[test]
    fn side_files_stay_inside_the_skill() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("s/ref")).unwrap();
        fs::write(dir.path().join("s/ref/a.md"), "A").unwrap();
        fs::write(dir.path().join("secret"), "x").unwrap();
        let skill = Skill {
            name: "s".into(),
            dir: dir.path().join("s"),
            ..Skill::default()
        };
        assert_eq!(read_skill_file(&skill, "ref/a.md").unwrap(), "A");
        assert_eq!(read_skill_file(&skill, "./ref/../ref/a.md").unwrap(), "A");
        for path in ["../secret", "", ".", "ref/../../secret", "/etc/passwd"] {
            assert!(
                read_skill_file(&skill, path).unwrap_err().contains("outside"),
                "{path}"
            );
        }
        assert_eq!(
            read_skill_file(&skill, "ref/b.md").unwrap_err(),
            "No file \"ref/b.md\" in skill s."
        );
    }
}
