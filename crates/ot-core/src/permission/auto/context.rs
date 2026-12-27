//! What the classifier gets besides the transcript: the workspace's git remotes, branch and uncommitted
//! changes, and the user's INVESTOR.md, which the agent cannot write. Nothing is read from the project folder
//! as instructions.

use super::log::clip;
use ot_base::re;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long one folder's git facts are reused: a review per call must not start git each time.
const CACHE: Duration = Duration::from_secs(30);
const GIT_TIMEOUT: Duration = Duration::from_secs(3);

/// None when git is missing, fails or is slow.
fn git(root: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new("git")
        // A repository's own config could run a program on `git status`: turned off.
        .args(["-c", "core.fsmonitor=false", "--no-optional-locks"])
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut text)
            .ok()
            .map(|_| text)
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let text = reader.join().ok()??;
    status
        .success()
        .then(|| String::from_utf8_lossy(&text).into_owned())
}

/// One line from `git status --porcelain=v1 --branch` and `git remote -v`.
fn format_facts(root: &str, status: &str, remotes: Option<&str>) -> String {
    let mut lines = status.lines().filter(|l| !l.trim().is_empty());
    let head = re!(r"^##\s*").replace(lines.next().unwrap_or_default(), "");
    let branch = Some(head.trim()).filter(|b| !b.is_empty()).unwrap_or("unknown");
    let changes = lines.count();
    let mut push: Vec<String> = Vec::new();
    for line in remotes
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_suffix("(push)"))
    {
        let line = re!(r"\s+").replacen(line.trim_end(), 1, " ").into_owned();
        if !push.contains(&line) {
            push.push(line);
        }
    }
    let remotes = if push.is_empty() {
        "; no remotes.".to_owned()
    } else {
        format!(
            "; remotes {}. These remotes are the trusted repo: pushing the session's own work there is inside the trust boundary (secrets and private data in what is pushed still count as exfiltration); any other remote is external.",
            push.join(", ")
        )
    };
    format!(
        "Git repository at {root}: branch {branch}; {changes} uncommitted change(s) to tracked files{remotes}"
    )
}

#[derive(Default)]
struct Known {
    /// Taken once per conversation: the trusted repository is what it was when the user started, so a remote
    /// the agent adds later never becomes trusted.
    remotes: Option<Option<String>>,
    line: Option<(Instant, Option<String>)>,
}

/// Git facts per workspace folder.
#[derive(Default)]
pub struct GitContext(Mutex<HashMap<String, Known>>);

impl GitContext {
    pub fn reset(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    pub fn lines(&self, roots: &[String]) -> Vec<String> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut line = |root: &String| {
            let known = known.entry(root.clone()).or_default();
            if let Some((at, line)) = &known.line
                && at.elapsed() < CACHE
            {
                return line.clone();
            }
            let remotes = known.remotes.get_or_insert_with(|| git(root, &["remote", "-v"]));
            let status = git(
                root,
                &["status", "--porcelain=v1", "--branch", "--untracked-files=no"],
            );
            let line = status.map(|status| format_facts(root, &status, remotes.as_deref()));
            known.line = Some((Instant::now(), line.clone()));
            line
        };
        roots.iter().filter_map(&mut line).collect()
    }
}

/// INVESTOR.md as the classifier reads it: comments dropped, bounded.
pub fn profile_for_classifier(text: &str) -> Option<String> {
    let plain = re!(r"(?s)<!--.*?-->").replace_all(text, "");
    Some(plain.trim())
        .filter(|t| !t.is_empty())
        .map(|t| clip(t, 3_000))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/permission/auto/context";
        check_plain(module, "formatGitFacts", |a| {
            format_facts(
                a[0].as_str().unwrap(),
                a[1].as_str().unwrap(),
                a.get(2).and_then(|r| r.as_str()),
            )
            .into()
        });
        check_plain(module, "profileForClassifier", |a| {
            a[0].as_str().and_then(profile_for_classifier).into()
        });
    }

    #[test]
    fn remotes_are_those_of_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let run = |args: &[&str]| git(&root, args).unwrap();
        let context = GitContext::default();
        assert!(context.lines(std::slice::from_ref(&root)).is_empty());
        run(&["init", "-q"]);
        run(&["remote", "add", "origin", "https://a.vn/x.git"]);
        context.reset();
        assert!(
            context.lines(std::slice::from_ref(&root))[0]
                .contains("remotes origin https://a.vn/x.git. These")
        );
        run(&["remote", "add", "khac", "https://b.vn/x.git"]);
        context.0.lock().unwrap().get_mut(&root).unwrap().line = None;
        assert!(!context.lines(std::slice::from_ref(&root))[0].contains("b.vn"));
    }
}
