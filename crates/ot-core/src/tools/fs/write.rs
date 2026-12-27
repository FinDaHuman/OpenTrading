//! `write_file` and `edit_file`: the agent's own files (plans, reports, tables, pages) and edits to the user's.
//!
//! - an existing file is changed only after read_file showed it (whole, for an overwrite) and only while it is
//!   unchanged since, checked again under the write lock;
//! - the encoding, BOM and CRLF of an existing file are kept;
//! - a new file is created exclusively, so one that appeared meanwhile is not lost;
//! - every change is copied first, so /undo can put it back.
//!
//! Where a write may go is the permission gate's business.

use super::blocking;
use crate::diff::{Diff, line_diff, new_file_diff};
use crate::fs::history::FileHistory;
use crate::fs::safety::WriteCheck;
use crate::fs::state::{FileState, hash_bytes};
use crate::fs::text::{Encoding, decode, encode, is_binary, split_lines};
use crate::fs::workspace::Workspace;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{ApprovalPreview, Effect, Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::js;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_WRITE_CHARS: usize = 2_000_000;

#[derive(Clone)]
pub struct WriteDeps {
    pub workspace: Arc<Workspace>,
    pub state: Arc<FileState>,
    pub history: Arc<FileHistory>,
}

/// The bytes of a file; none when it does not exist.
fn read(file: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::metadata(file) {
        Err(_) => Ok(None),
        Ok(info) if !info.is_file() => Err(format!("{} is a directory.", file.display())),
        Ok(_) => fs::read(file)
            .map(Some)
            .map_err(|e| format!("Could not read {}: {e}", file.display())),
    }
}

impl WriteDeps {
    fn file(&self, input: &Value) -> PathBuf {
        self.workspace
            .resolve(input["path"].as_str().unwrap_or_default())
            .into()
    }

    fn check(&self, input: &Value) -> Option<WriteCheck> {
        Some(
            self.workspace
                .write_check(&self.workspace.resolve(input["path"].as_str()?)),
        )
    }

    fn scope(&self, input: &Value) -> Option<String> {
        self.check(input).and_then(|c| {
            if let WriteCheck::Scope(scope) = c {
                Some(scope)
            } else {
                None
            }
        })
    }

    fn block(&self, input: &Value) -> Option<String> {
        self.check(input).and_then(|c| {
            if let WriteCheck::Block(why) = c {
                Some(why)
            } else {
                None
            }
        })
    }

    /// Fails unless `file` (holding `bytes` now) was read, `whole` for an overwrite, and is unchanged since.
    fn was_read(&self, file: &Path, bytes: &[u8], whole: bool) -> Result<(), String> {
        let name = file.display();
        let Some(seen) = self.state.get(file) else {
            let what = if whole { "overwriting" } else { "editing" };
            return Err(format!(
                "{name} has not been read: call read_file before {what} it (so no unseen content is lost)."
            ));
        };
        if whole && !seen.full {
            return Err(format!(
                "Only part of {name} has been read: read it whole with read_file before overwriting it, or use edit_file to change the exact place."
            ));
        }
        if hash_bytes(bytes) != seen.hash {
            return Err(format!(
                "{name} changed since the last read_file (the user or another program edited it). Read it again before writing."
            ));
        }
        Ok(())
    }

    fn commit(
        &self,
        file: &Path,
        before: Option<&[u8]>,
        after: &[u8],
        tool: &'static str,
    ) -> Result<(), String> {
        let write = || {
            if before.is_some() {
                return fs::write(file, after);
            }
            if let Some(dir) = file.parent() {
                fs::create_dir_all(dir)?;
            }
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(file)?
                .write_all(after)
        };
        self.history
            .change(file, before, after, tool, write)
            .map_err(|e| match e.kind() {
                ErrorKind::AlreadyExists => format!(
                    "{} was just created by another program. Read it with read_file before writing.",
                    file.display()
                ),
                _ => format!("Could not write {}: {e}", file.display()),
            })?;
        self.state.record(file, hash_bytes(after), true, None);
        Ok(())
    }
}

fn preview(title: String, diff: Diff) -> ApprovalPreview {
    ApprovalPreview {
        title,
        diff: diff.lines,
        added: diff.added,
        removed: diff.removed,
    }
}

/// Sent by name only in ‖; declared in full once the mode lets it write.
fn local(def: ToolDef) -> ToolDef {
    ToolDef {
        read_only: false,
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        effect: Some(Effect::File),
        approval_group: Some("file-edit".into()),
        ..def
    }
}

struct WriteFile(WriteDeps);

pub fn write_file(deps: WriteDeps) -> ToolDef {
    local(ToolDef::new(
        "write_file",
        "Creates or overwrites a whole text file (path relative to the workspace, file name without Vietnamese diacritics). Use when the user wants a result saved as a file (.md, .csv, .json, self-contained .html). Do not use to change a few places (use edit_file) or when the user only asks a question. Read an existing file with read_file before overwriting it.",
        tool_schema!("write_file"),
        WriteFile(deps),
    ))
}

impl WriteDeps {
    fn may_overwrite(&self, file: &Path, content: &str) -> Result<Option<Vec<u8>>, String> {
        let len = js::len(content);
        if len > MAX_WRITE_CHARS {
            return Err(format!(
                "Content too long ({len} characters, at most {MAX_WRITE_CHARS})."
            ));
        }
        let current = read(file)?;
        if let Some(bytes) = &current {
            if is_binary(file, bytes) {
                return Err(format!(
                    "{} is a binary file; write_file does not overwrite binary files.",
                    file.display()
                ));
            }
            self.was_read(file, bytes, true)?;
        }
        Ok(current)
    }

    fn overwrite(&self, file: &Path, content: &str) -> Result<String, String> {
        // Again under the write lock: the user may have edited the file while the prompt was up.
        let current = self.may_overwrite(file, content)?;
        let (mut text, mut encoding) = (content.to_owned(), Encoding::Utf8);
        if let Some(bytes) = &current {
            let old = decode(bytes);
            encoding = old.encoding;
            if old.crlf && !text.contains("\r\n") {
                text = text.replace('\n', "\r\n");
            }
        }
        self.commit(file, current.as_deref(), &encode(&text, encoding), "write_file")?;
        let (name, lines) = (file.display(), split_lines(&text).len());
        Ok(if current.is_some() {
            format!("Overwrote {name} ({lines} lines). The user can undo with /undo.")
        } else {
            format!("Created {name} ({lines} lines).")
        })
    }
}

fn content(input: &Value) -> String {
    input["content"].as_str().unwrap_or_default().to_owned()
}

#[async_trait]
impl Tool for WriteFile {
    fn ask_for(&self, input: &Value) -> Option<String> {
        self.0.scope(input)
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn block_for(&self, input: &Value) -> Option<String> {
        self.0.block(input)
    }

    fn subject(&self, input: &Value) -> Option<String> {
        Some(self.0.workspace.resolve(input["path"].as_str()?))
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("write_file {}", input["path"].as_str()?))
    }

    async fn validate(&self, input: &Value) -> Result<(), String> {
        let (deps, file, content) = (self.0.clone(), self.0.file(input), content(input));
        blocking(move || deps.may_overwrite(&file, &content).map(|_| ())).await
    }

    async fn auto_safe(&self, input: &Value) -> bool {
        let file = self.0.file(input);
        self.0.history.created_here(&file) || !file.exists()
    }

    async fn preview(&self, input: &Value) -> Option<ApprovalPreview> {
        let (file, content) = (self.0.file(input), content(input));
        let old = read(&file).ok()?;
        let name = file.display();
        Some(match old {
            None => {
                let diff = new_file_diff(&content);
                preview(format!("{name} (mới, {} dòng)", diff.added), diff)
            }
            Some(bytes) => {
                let diff = line_diff(&decode(&bytes).text, &content);
                preview(
                    format!("{name} (ghi đè, +{} −{} dòng)", diff.added, diff.removed),
                    diff,
                )
            }
        })
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let (deps, file, content) = (self.0.clone(), self.0.file(&input), content(&input));
        blocking(move || deps.overwrite(&file, &content))
            .await
            .map(Reply::from)
    }
}

const SINGLE_CURLY: [char; 4] = ['‘', '’', '‚', '‛'];
const DOUBLE_CURLY: [char; 4] = ['“', '”', '„', '‟'];

fn straight(c: char) -> char {
    if SINGLE_CURLY.contains(&c) {
        '\''
    } else if DOUBLE_CURLY.contains(&c) {
        '"'
    } else {
        c
    }
}

/// Straight quotes styled like the file's curly ones: opening after a space or a bracket.
fn curlify(text: &str) -> String {
    let mut before = ' ';
    text.chars()
        .map(|c| {
            let opening = before.is_whitespace() || "([{—–-".contains(before);
            before = c;
            match (c, opening) {
                ('"', true) => '“',
                ('"', false) => '”',
                ('\'', true) => '‘',
                ('\'', false) => '’',
                _ => c,
            }
        })
        .collect()
}

/// The passage of `text` that is `target` but for straight quotes where the file has curly ones (Word
/// exports).
fn find_curly(text: &str, target: &str) -> Option<String> {
    let plain = |s: &str| s.chars().map(straight).collect::<String>();
    let (hay, needle) = (plain(text), plain(target));
    let skip = hay[..hay.find(&needle)?].chars().count();
    Some(text.chars().skip(skip).take(needle.chars().count()).collect())
}

/// The edited text and how many places changed. Works on LF text; the caller restores CRLF.
fn apply_edit(text: &str, old: &str, new: &str, all: bool) -> Result<(String, usize), String> {
    if old.is_empty() {
        return Err("old_string is empty: use write_file to create a new file.".into());
    }
    if old == new {
        return Err("old_string and new_string are identical: nothing to change.".into());
    }
    let mut target = old.replace("\r\n", "\n");
    let mut new = new.replace("\r\n", "\n");
    if !text.contains(&target)
        && let Some(actual) = find_curly(text, &target)
    {
        if actual.contains(|c| straight(c) != c) {
            new = curlify(&new);
        }
        target = actual;
    }
    match text.matches(&target).count() {
        0 => Err("old_string was not found in the file. Check every character, space and line break (read that part again with read_file); do not copy line numbers into old_string.".into()),
        n if n > 1 && !all => Err(format!("old_string occurs {n} times. Add surrounding lines to make it unique, or set replace_all=true to change every occurrence.")),
        n => Ok((text.replace(&target, &new), n)),
    }
}

struct EditFile(WriteDeps);

pub fn edit_file(deps: WriteDeps) -> ToolDef {
    local(ToolDef::new(
        "edit_file",
        "Edits a passage in an existing text file: replaces old_string with new_string (old_string must match character for character and occur once, unless replace_all=true). The file must have been read with read_file in this session; keep the file's indentation and do not copy read_file's line numbers into old_string. Use to update a few places in an existing plan, report, note or table. Do not use to create a file or rewrite most of one (use write_file). The user approves each edit (the diff is shown in a dialog) and can undo it.",
        tool_schema!("edit_file"),
        EditFile(deps),
    ))
}

struct Edit {
    current: Vec<u8>,
    encoding: Encoding,
    crlf: bool,
    /// LF text before and after.
    before: String,
    after: String,
    count: usize,
}

impl WriteDeps {
    fn plan(&self, file: &Path, input: &Value) -> Result<Edit, String> {
        let name = file.display();
        let current =
            read(file)?.ok_or_else(|| format!("No file {name}. Create a new file with write_file."))?;
        if is_binary(file, &current) {
            return Err(format!(
                "{name} is a binary file; edit_file only edits text files."
            ));
        }
        self.was_read(file, &current, false)?;
        let decoded = decode(&current);
        let before = decoded.text.replace("\r\n", "\n");
        let text = |key: &str| input[key].as_str().unwrap_or_default();
        let (after, count) = apply_edit(
            &before,
            text("old_string"),
            text("new_string"),
            input["replace_all"] == true,
        )?;
        Ok(Edit {
            current,
            encoding: decoded.encoding,
            crlf: decoded.crlf,
            before,
            after,
            count,
        })
    }

    fn edit(&self, file: &Path, input: &Value) -> Result<String, String> {
        // Planned again under the write lock: compare and swap with what read_file saw.
        let edit = self.plan(file, input)?;
        let text = if edit.crlf {
            edit.after.replace('\n', "\r\n")
        } else {
            edit.after.clone()
        };
        self.commit(
            file,
            Some(&edit.current),
            &encode(&text, edit.encoding),
            "edit_file",
        )?;
        let diff = line_diff(&edit.before, &edit.after);
        let places = if edit.count > 1 {
            format!(" ({} places)", edit.count)
        } else {
            String::new()
        };
        Ok(format!(
            "Edited {}{places}: +{} −{} lines. The user can undo with /undo.",
            file.display(),
            diff.added,
            diff.removed
        ))
    }
}

#[async_trait]
impl Tool for EditFile {
    fn ask_for(&self, input: &Value) -> Option<String> {
        self.0.scope(input)
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn block_for(&self, input: &Value) -> Option<String> {
        self.0.block(input)
    }

    fn subject(&self, input: &Value) -> Option<String> {
        Some(self.0.workspace.resolve(input["path"].as_str()?))
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("edit_file {}", input["path"].as_str()?))
    }

    async fn validate(&self, input: &Value) -> Result<(), String> {
        let (deps, file, input) = (self.0.clone(), self.0.file(input), input.clone());
        blocking(move || deps.plan(&file, &input).map(|_| ())).await
    }

    async fn auto_safe(&self, input: &Value) -> bool {
        self.0.history.created_here(&self.0.file(input))
    }

    async fn preview(&self, input: &Value) -> Option<ApprovalPreview> {
        let file = self.0.file(input);
        let edit = self.0.plan(&file, input).ok()?;
        let diff = line_diff(&edit.before, &edit.after);
        let places = if edit.count > 1 {
            format!(" {} chỗ", edit.count)
        } else {
            String::new()
        };
        Some(preview(
            format!(
                "{} (sửa{places}, +{} −{} dòng)",
                file.display(),
                diff.added,
                diff.removed
            ),
            diff,
        ))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let (deps, file) = (self.0.clone(), self.0.file(&input));
        blocking(move || deps.edit(&file, &input)).await.map(Reply::from)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::check_defs;
    use serde_json::json;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/fs/write", "applyEdit", |a| {
            let text = |i: usize| a[i].as_str().unwrap();
            match apply_edit(text(0), text(1), text(2), a.get(3).is_some_and(|all| all == true)) {
                Ok((text, count)) => json!({ "text": text, "count": count }),
                Err(error) => json!({ "error": error }),
            }
        });
    }

    fn deps(dir: &Path) -> WriteDeps {
        let root = dir.join("a/w");
        fs::create_dir_all(&root).unwrap();
        WriteDeps {
            workspace: Arc::new(Workspace::with(
                &dir.join("nha"),
                &dir.join("nha/.opentrading"),
                &root,
                &[],
                None,
            )),
            state: Arc::default(),
            history: Arc::new(FileHistory::new(&dir.join("h"))),
        }
    }

    #[test]
    fn declared_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let (workspace, state) = (deps.workspace.clone(), deps.state.clone());
        check_defs(vec![
            write_file(deps.clone()),
            edit_file(deps),
            super::super::read_file(workspace.clone(), state),
            super::super::glob_files(workspace.clone()),
            super::super::grep_files(workspace),
        ]);
    }

    #[tokio::test]
    async fn a_file_is_changed_only_as_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let (write, edit) = (WriteFile(deps.clone()), EditFile(deps.clone()));
        let file = deps.file(&json!({ "path": "con/a.md" }));
        let new = json!({ "path": "con/a.md", "content": "một\nhai\n" });
        assert!(
            write.auto_safe(&new).await
                && write
                    .preview(&new)
                    .await
                    .unwrap()
                    .title
                    .ends_with("a.md (mới, 2 dòng)")
        );
        let run = async |tool: &dyn Tool, input: &Value| {
            tool.execute(input.clone(), ToolContext::new("c"))
                .await
                .map(|r| r.output)
        };
        assert!(run(&write, &new).await.unwrap().starts_with("Created "));
        let change = json!({ "path": "con/a.md", "old_string": "hai", "new_string": "ba" });
        // What the tool wrote counts as read.
        assert!(run(&edit, &change).await.unwrap().contains("+1 −1 lines"));
        // The user's own encoding and line ends stay.
        fs::write(&file, encode("một\r\nba\r\n", Encoding::Utf16Le)).unwrap();
        assert!(
            edit.validate(&change)
                .await
                .unwrap_err()
                .contains("changed since the last read_file")
        );
        deps.state.clear();
        assert!(
            write
                .validate(&new)
                .await
                .unwrap_err()
                .contains("has not been read")
        );
        super::super::read_path(&file, &Default::default(), Some(&deps.state)).unwrap();
        let back = json!({ "path": "con/a.md", "old_string": "ba", "new_string": "hai" });
        assert!(
            edit.preview(&back)
                .await
                .unwrap()
                .title
                .ends_with("(sửa, +1 −1 dòng)")
        );
        run(&edit, &back).await.unwrap();
        assert_eq!(
            decode(&fs::read(&file).unwrap()),
            decode(&encode("một\r\nhai\r\n", Encoding::Utf16Le))
        );
        assert!(
            run(&write, &json!({ "path": "con/a.md", "content": "x\ny\n" }))
                .await
                .unwrap()
                .starts_with("Overwrote")
        );
        assert_eq!(decode(&fs::read(&file).unwrap()).text, "x\r\ny\r\n");
        // Seen in part: an exact place may change, the whole may not, until the rest was read too.
        deps.state.clear();
        let page = |offset, limit| super::super::read::ReadOptions {
            offset: Some(offset),
            limit: Some(limit),
            ..Default::default()
        };
        let read = |options| super::super::read_path(&file, &options, Some(&deps.state)).unwrap();
        read(page(1, 1));
        assert!(write.validate(&new).await.unwrap_err().contains("Only part of"));
        assert!(
            edit.validate(&json!({ "path": "con/a.md", "old_string": "x", "new_string": "z" }))
                .await
                .is_ok()
        );
        read(page(2, 1));
        assert!(write.validate(&new).await.is_ok());
        assert_eq!(deps.history.list().len(), 4);
        deps.history.undo(4, false).unwrap();
        assert!(decode(&fs::read(&file).unwrap()).text.contains("hai"));
    }
}
