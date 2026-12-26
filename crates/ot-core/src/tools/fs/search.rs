//! `glob_files` and `grep_files` over a folder, the workspace by default. Version-control and package folders
//! are pruned and key files are never opened. Results come newest first.

use super::blocking;
use crate::fs::text::{decode, is_binary, split_lines};
use crate::fs::walk::{Entry, walk};
use crate::fs::workspace::Workspace;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use globset::GlobBuilder;
use ot_base::js::{self, locale_compare};
use serde::Deserialize;
use serde_json::Value;
use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tokio_util::sync::CancellationToken;

const GLOB_LIMIT: usize = 100;
const GREP_HEAD_LIMIT: usize = 250;
/// The same cap as read_file's text files: whatever it can read, grep can search.
const GREP_MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
const GREP_MAX_LINE: usize = 500;
const STOPPED_EARLY: &str =
    "(The directory is too large and the search stopped early: results may be incomplete; narrow path.)";
const NOTHING_EARLY: &str = " (The directory is too large and the search stopped early: narrow path.)";

fn modified(file: &Path) -> SystemTime {
    fs::metadata(file)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Newest first; equal times by path.
fn newest_first<T>(items: &mut [T], entry: impl Fn(&T) -> &Entry) {
    items.sort_by(|a, b| locale_compare(&entry(a).rel, &entry(b).rel));
    items.sort_by_cached_key(|item| Reverse(modified(&entry(item).path)));
}

/// A pattern without `/` matches the file name at any depth (`*.csv`).
fn matcher(pattern: &str) -> Result<impl Fn(&str) -> bool, String> {
    let glob = GlobBuilder::new(pattern).literal_separator(true).build();
    let glob = glob
        .map_err(|e| format!("Invalid pattern \"{pattern}\": {}", e.kind()))?
        .compile_matcher();
    let anywhere = !pattern.contains('/');
    Ok(move |rel: &str| {
        glob.is_match(rel) || (anywhere && glob.is_match(rel.rsplit('/').next().unwrap_or_default()))
    })
}

/// The folder of a search asks first when it is a secret tree, a network path or an odd spelling.
fn root_scope(workspace: &Workspace, input: &Value) -> Option<String> {
    workspace.read_scope(&workspace.resolve(input["path"].as_str()?))
}

fn root_of(workspace: &Workspace, input: &Value) -> String {
    input["path"]
        .as_str()
        .map_or_else(|| workspace.primary.clone(), |raw| workspace.resolve(raw))
}

fn in_folder(input: &Value) -> String {
    input["path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(|p| format!(" trong {p}"))
        .unwrap_or_default()
}

struct GlobFiles(Arc<Workspace>);

pub fn glob_files(workspace: Arc<Workspace>) -> ToolDef {
    let def = ToolDef::new(
        "glob_files",
        "Finds files by name pattern (glob, e.g. \"*.pdf\", \"bao-cao/**/*.md\"), most recently modified first, at most 100. Use to see which files exist before reading. Not for searching text inside files (use grep_files).",
        tool_schema!("glob_files"),
        GlobFiles(workspace),
    );
    // Not deferred by default: hidden, turns listed files with the shell instead.
    ToolDef {
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        ..def
    }
}

fn glob(
    workspace: &Workspace,
    root: &str,
    pattern: &str,
    cancel: &CancellationToken,
) -> Result<String, String> {
    match fs::metadata(root) {
        Err(_) => return Err(format!("No directory {root}.")),
        Ok(info) if !info.is_dir() => {
            return Err(format!(
                "{root} is a file, not a directory (read it with read_file)."
            ));
        }
        Ok(_) => {}
    }
    let (mut files, capped) = walk(Path::new(root), &workspace.places, cancel, matcher(pattern)?)?;
    if files.is_empty() {
        return Ok(format!(
            "No file matches \"{pattern}\" in {root}.{}",
            if capped { NOTHING_EARLY } else { "" }
        ));
    }
    newest_first(&mut files, |f| f);
    let more = if files.len() > GLOB_LIMIT {
        format!(" (showing the {GLOB_LIMIT} newest; narrow the pattern or path)")
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "{} files match \"{pattern}\" in {root}{more}:",
        files.len()
    )];
    lines.extend(
        files
            .iter()
            .take(GLOB_LIMIT)
            .map(|f| f.path.display().to_string()),
    );
    lines.extend(capped.then(|| STOPPED_EARLY.to_owned()));
    Ok(lines.join("\n"))
}

#[async_trait]
impl Tool for GlobFiles {
    fn ask_for(&self, input: &Value) -> Option<String> {
        root_scope(&self.0, input)
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn subject(&self, input: &Value) -> Option<String> {
        Some(root_of(&self.0, input))
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "glob_files {}{}",
            input["pattern"].as_str()?,
            in_folder(input)
        ))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let (workspace, root) = (self.0.clone(), root_of(&self.0, &input));
        let pattern = input["pattern"].as_str().unwrap_or_default().to_owned();
        blocking(move || glob(&workspace, &root, &pattern, &ctx.cancel))
            .await
            .map(Reply::from)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    FilesWithMatches,
    Content,
    Count,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Grep {
    pattern: String,
    glob: Option<String>,
    ignore_case: bool,
    output_mode: Mode,
    context: usize,
    head_limit: Option<usize>,
}

struct GrepFiles(Arc<Workspace>);

pub fn grep_files(workspace: Arc<Workspace>) -> ToolDef {
    let def = ToolDef::new(
        "grep_files",
        "Searches text (JavaScript regex) in the text files of a directory or one file. output_mode: files_with_matches (default), content (matching lines, plus context), count. Use to find a ticker, number or keyword across many files or in a long file. Not for finding files by name (use glob_files); does not read PDFs or images.",
        tool_schema!("grep_files"),
        GrepFiles(workspace),
    );
    ToolDef {
        deferrable: true,
        defer_by_default: true,
        source: Some(LOCAL_SOURCE.into()),
        ..def
    }
}

struct Hit {
    file: Entry,
    count: usize,
    rows: Vec<String>,
}

/// What was not searched is always said: "not found" must never mean "not looked at".
fn skipped_note(too_big: &[PathBuf], unreadable: &[PathBuf]) -> Option<String> {
    let list = |files: &[PathBuf]| {
        let names: Vec<String> = files.iter().take(5).map(|f| f.display().to_string()).collect();
        let more = if files.len() > 5 {
            format!(", … (+{})", files.len() - 5)
        } else {
            String::new()
        };
        names.join(", ") + &more
    };
    let big = (!too_big.is_empty()).then(|| {
        format!(
            "skipped {} files over {} MiB: {}",
            too_big.len(),
            GREP_MAX_FILE_BYTES / 1024 / 1024,
            list(too_big)
        )
    });
    let bad = (!unreadable.is_empty())
        .then(|| format!("could not read {} files: {}", unreadable.len(), list(unreadable)));
    let parts: Vec<String> = big.into_iter().chain(bad).collect();
    (!parts.is_empty()).then(|| {
        format!(
            "{}; results may be incomplete (read the part you need with read_file and offset/limit).",
            parts.join("; ")
        )
    })
}

fn grep(
    workspace: &Workspace,
    target: &str,
    input: &Grep,
    cancel: &CancellationToken,
) -> Result<String, String> {
    let pattern = &input.pattern;
    let flags = if input.ignore_case { "(?i)" } else { "" };
    let regex = fancy_regex::Regex::new(&format!("{flags}{pattern}"))
        .map_err(|e| format!("Invalid pattern \"{pattern}\": {e}"))?;
    let root = Path::new(target);
    let info = fs::metadata(root).map_err(|_| format!("No file or directory {target}."))?;
    let (files, capped) = if info.is_file() {
        let rel = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        (
            vec![Entry {
                path: root.into(),
                rel,
            }],
            false,
        )
    } else {
        let accept = input.glob.as_deref().map(matcher).transpose()?;
        walk(root, &workspace.places, cancel, |rel| {
            accept.as_ref().is_none_or(|accept| accept(rel))
        })?
    };
    let content = input.output_mode == Mode::Content;
    let around = if content { input.context } else { 0 };
    let mut hits: Vec<Hit> = Vec::new();
    let (mut too_big, mut unreadable) = (Vec::new(), Vec::new());
    for file in files {
        if cancel.is_cancelled() {
            return Err("Cancelled.".into());
        }
        if fs::metadata(&file.path).is_ok_and(|m| m.len() > GREP_MAX_FILE_BYTES) {
            too_big.push(file.path);
            continue;
        }
        let Ok(bytes) = fs::read(&file.path) else {
            unreadable.push(file.path);
            continue;
        };
        if is_binary(&file.path, &bytes) {
            continue;
        }
        let text = decode(&bytes).text;
        let lines = split_lines(&text);
        let matched: Vec<usize> = (0..lines.len())
            .filter(|i| regex.is_match(lines[*i]).unwrap_or(false))
            .collect();
        if matched.is_empty() {
            continue;
        }
        let mut rows = Vec::new();
        if content {
            let mut next = 0;
            for i in &matched {
                let from = i.saturating_sub(around).max(next);
                if !rows.is_empty() && from > next {
                    rows.push("--".into());
                }
                for (j, line) in lines.iter().enumerate().take(i + around + 1).skip(from) {
                    let mark = if j == *i { ':' } else { '-' };
                    let cut = if js::len(line) > GREP_MAX_LINE { "…" } else { "" };
                    rows.push(format!(
                        "{}:{}{mark}{}{cut}",
                        file.path.display(),
                        j + 1,
                        js::head(line, GREP_MAX_LINE)
                    ));
                    next = j + 1;
                }
            }
        }
        hits.push(Hit {
            file,
            count: matched.len(),
            rows,
        });
    }
    let skipped = skipped_note(&too_big, &unreadable);
    if hits.is_empty() {
        if let Some(skipped) = skipped.as_ref().filter(|_| info.is_file()) {
            return Err(format!("Could not search {target}: {skipped}"));
        }
        let skipped = skipped.map(|s| format!("\n({s})")).unwrap_or_default();
        return Ok(format!(
            "\"{pattern}\" not found in {target}.{}{skipped}",
            if capped { NOTHING_EARLY } else { "" }
        ));
    }
    let total: usize = hits.iter().map(|h| h.count).sum();
    let found = hits.len();
    if !content {
        newest_first(&mut hits, |h| &h.file);
    }
    let out: Vec<String> = match input.output_mode {
        Mode::FilesWithMatches => hits.iter().map(|h| h.file.path.display().to_string()).collect(),
        Mode::Count => hits
            .iter()
            .map(|h| format!("{}:{}", h.file.path.display(), h.count))
            .collect(),
        Mode::Content => hits.into_iter().flat_map(|h| h.rows).collect(),
    };
    let limit = input.head_limit.unwrap_or(GREP_HEAD_LIMIT);
    let more = if out.len() > limit {
        format!(
            " (showing {limit}/{} result lines; raise head_limit or narrow path/glob)",
            out.len()
        )
    } else {
        String::new()
    };
    let mut lines = vec![format!("{total} matching lines in {found} files{more}:")];
    lines.extend(out.into_iter().take(limit));
    lines.extend(capped.then(|| STOPPED_EARLY.to_owned()));
    lines.extend(skipped.map(|s| format!("({s})")));
    Ok(lines.join("\n"))
}

#[async_trait]
impl Tool for GrepFiles {
    fn ask_for(&self, input: &Value) -> Option<String> {
        root_scope(&self.0, input)
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn subject(&self, input: &Value) -> Option<String> {
        Some(root_of(&self.0, input))
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "grep_files \"{}\"{}",
            input["pattern"].as_str()?,
            in_folder(input)
        ))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let (workspace, target) = (self.0.clone(), root_of(&self.0, &input));
        let options = Grep::deserialize(&input).map_err(|e| e.to_string())?;
        blocking(move || grep(&workspace, &target, &options, &ctx.cancel))
            .await
            .map(Reply::from)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_and_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a").join("w");
        fs::create_dir_all(root.join("nhỏ/.git")).unwrap();
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        write("a.md", "HPG 27.5\nhai\nba\nbốn\nHPG lần hai\n");
        write("nhỏ/b.md", "hpg\n");
        write("nhỏ/.git/c.md", "HPG\n");
        write(".env", "HPG\n");
        let ws = Workspace::with(
            &dir.path().join("nha"),
            &dir.path().join("nha/.opentrading"),
            &root,
            &[],
            None,
        );
        let cancel = CancellationToken::new();
        let at = |name: &str| {
            root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR))
                .display()
                .to_string()
        };
        let found = |pattern: &str| glob(&ws, &ws.primary, pattern, &cancel).unwrap();
        assert!(found("*.md").starts_with("2 files match \"*.md\""));
        assert!(
            found("nhỏ/*.md").ends_with(&at("nhỏ/b.md")) && found("*.pdf").starts_with("No file matches")
        );
        assert!(
            glob(&ws, &at("a.md"), "*", &cancel)
                .unwrap_err()
                .contains("is a file")
        );
        let run = |input: Grep| grep(&ws, &ws.primary, &input, &cancel).unwrap();
        let hpg = Grep {
            pattern: "HPG".into(),
            ..Grep::default()
        };
        assert_eq!(
            run(hpg.clone()),
            format!("2 matching lines in 1 files:\n{}", at("a.md"))
        );
        assert!(
            run(Grep {
                ignore_case: true,
                output_mode: Mode::Count,
                ..hpg.clone()
            })
            .contains(&format!("{}:1", at("nhỏ/b.md")))
        );
        let text = run(Grep {
            output_mode: Mode::Content,
            context: 1,
            ..hpg.clone()
        });
        let file = at("a.md");
        assert_eq!(
            text,
            format!(
                "2 matching lines in 1 files:\n{file}:1:HPG 27.5\n{file}:2-hai\n--\n{file}:4-bốn\n{file}:5:HPG lần hai"
            )
        );
        assert!(
            run(Grep {
                pattern: "HPG(?= lần)".into(),
                glob: Some("*.md".into()),
                ..Grep::default()
            })
            .starts_with("1 matching")
        );
        assert!(
            grep(
                &ws,
                &ws.primary,
                &Grep {
                    pattern: "(".into(),
                    ..Grep::default()
                },
                &cancel
            )
            .unwrap_err()
            .starts_with("Invalid pattern")
        );
    }
}
