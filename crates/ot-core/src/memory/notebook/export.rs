//! The notebook as Markdown, to read outside the app. A copy, never read back into the store: the current
//! version of each live entry.

use super::admin::{Entry, Group};
use jiff::tz::{TimeZone, offset};
use jiff::{Timestamp, ZonedDateTime};
use ot_base::{js, re};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

fn folder_of(group: Group) -> &'static str {
    match group {
        Group::Constraint => "rang-buoc",
        Group::Style => "cach-trinh-bay",
        Group::Thesis => "luan-diem",
        Group::Lesson => "bai-hoc",
        Group::Decision => "quyet-dinh",
    }
}

fn vietnam(at: Timestamp) -> ZonedDateTime {
    at.to_zoned_datetime(TimeZone::fixed(offset(7)))
}

fn heading(e: &Entry) -> String {
    let version = e.version.unwrap_or_default();
    match e.group {
        Group::Decision => e.title.clone(),
        Group::Thesis => format!("{} · bản {version}", e.title),
        _ => format!("#{} · bản {version}", e.id),
    }
}

/// A stored line that starts like a heading or a quote is shown as text.
fn plain(text: &str) -> String {
    re!(r"(?m)^(\s*)([#>])")
        .replace_all(text, r"$1\$2")
        .replace("\r\n", "\n")
}

fn groups(decisions: bool) -> impl Iterator<Item = Group> {
    Group::ALL
        .into_iter()
        .filter(move |g| decisions || *g != Group::Decision)
}

fn exported_at(at: Timestamp) -> String {
    format!(
        "Xuất lúc {} (giờ Việt Nam). ",
        vietnam(at).strftime("%H:%M ngày %d/%m/%Y")
    )
}

pub fn render_markdown(entries: &[Entry], decisions: bool, at: Timestamp) -> String {
    let mut out = format!(
        "# Sổ ghi nhớ\n\n{}File xuất là bản sao; xoá trong sổ không xoá file này.\n",
        exported_at(at)
    );
    for group in groups(decisions) {
        out += &format!("\n## {}\n", group.name());
        let mut of = entries.iter().filter(|e| e.group == group).peekable();
        if of.peek().is_none() {
            out += "\n(trống)\n";
        }
        for e in of {
            out += &format!("\n### {}\n\n{}\n", heading(e), plain(&e.detail));
        }
    }
    out
}

/// A file name every system takes: ASCII, lower case, "-" between words, at most 50 characters.
fn slug(text: &str) -> String {
    let bare: String = text.nfd().collect();
    let bare = re!(r"\p{M}")
        .replace_all(&bare, "")
        .replace(['đ', 'Đ'], "d")
        .to_lowercase();
    let joined = re!("[^a-z0-9]+").replace_all(&bare, "-");
    let short = js::head(joined.trim_matches('-'), 50).trim_end_matches('-');
    if short.is_empty() {
        "muc".into()
    } else {
        short.to_owned()
    }
}

/// The notebook as a folder: README.md lists every entry, and each group has a folder with one file per entry,
/// a frontmatter and then the same text as the single file. (path under the root, text)
pub fn render_folder(entries: &[Entry], decisions: bool, at: Timestamp) -> Vec<(String, String)> {
    let mut index = format!(
        "# Sổ ghi nhớ\n\n{}Thư mục xuất là bản sao: sửa ở đây không đổi sổ, xoá trong sổ không xoá các file này.\n",
        exported_at(at)
    );
    let mut files = Vec::new();
    let quoted = |text: &str| Value::from(text).to_string();
    for group in groups(decisions) {
        index += &format!("\n## {}\n\n", group.name());
        let mut taken = HashSet::new();
        for e in entries.iter().filter(|e| e.group == group) {
            let name = match group {
                Group::Thesis | Group::Decision => slug(&e.title),
                _ => format!("{:03}-{}", e.id, slug(&e.title)),
            };
            let names = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")));
            let name = names
                .into_iter()
                .find(|n| taken.insert(n.clone()))
                .unwrap_or(name);
            let file = format!("{}/{name}.md", folder_of(group));
            let heading = heading(e);
            let group = serde_json::to_value(group).unwrap_or_default();
            let mut text = format!(
                "---\nname: {}\ndescription: {}\ntype: {group}\nid: {}\n",
                quoted(&heading),
                quoted(&e.title),
                e.id
            );
            if let Some(version) = e.version {
                text += &format!("version: {version}\n");
            }
            if let Some(state) = &e.state {
                text += &format!("state: {}\n", quoted(state));
            }
            text += &format!(
                "created: {}\n---\n\n# {}\n\n{}\n",
                quoted(&e.created_at),
                plain(&heading),
                plain(&e.detail)
            );
            index += &format!("- [{}]({file})\n", re!(r"[\[\]]").replace_all(&heading, r"\$0"));
            files.push((file, text));
        }
        if taken.is_empty() {
            index += "(trống)\n";
        }
    }
    files.insert(0, ("README.md".into(), index));
    files
}

/// The day, then with the time: an existing copy is never replaced.
fn free_name(dir: &Path, at: Timestamp, extension: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let names =
        ["so-ghi-nho-%d-%m-%Y", "so-ghi-nho-%d-%m-%Y-%H%M%S"].map(|f| vietnam(at).strftime(f).to_string());
    let free = names
        .into_iter()
        .map(|n| dir.join(n + extension))
        .find(|p| !p.exists());
    free.ok_or_else(|| io::Error::other("đã có bản xuất cùng tên trong giây này; thử lại sau một giây"))
}

/// Readable by the user only, and never over a file that appeared meanwhile.
fn write_new(file: &Path, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

pub fn write_file(dir: &Path, text: &str, at: Timestamp) -> io::Result<PathBuf> {
    let file = free_name(dir, at, ".md")?;
    write_new(&file, text)?;
    Ok(file)
}

/// A failure removes what this call wrote, so half an export never passes for a whole one.
pub fn write_folder(dir: &Path, files: &[(String, String)], at: Timestamp) -> io::Result<PathBuf> {
    let root = free_name(dir, at, "")?;
    #[cfg_attr(windows, expect(unused_mut))]
    let mut private = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut private, 0o700);
    // Not recursive: refused when another export took the name meanwhile.
    private.create(&root)?;
    let write = || {
        for (path, text) in files {
            let file = path.split('/').fold(root.clone(), |at, part| at.join(part));
            if let Some(folder) = file.parent().filter(|f| !f.exists()) {
                private.create(folder)?;
            }
            write_new(&file, text)?;
        }
        Ok(())
    };
    write().inspect_err(|_: &io::Error| drop(fs::remove_dir_all(&root)))?;
    Ok(root)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain as value};
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/export";
        let entries = |v: &Value| serde_json::from_value::<Vec<Entry>>(value(v)).unwrap();
        let at = |v: &Value| Timestamp::from_millisecond(v["at"]["v"].as_i64().unwrap()).unwrap();
        check_plain(module, "slug", |a| slug(a[0].as_str().unwrap()).into());
        check_plain(module, "renderNotebookMarkdown", |a| {
            render_markdown(&entries(&a[0]), a[1]["decisions"] == true, at(&a[1])).into()
        });
        check_plain(module, "renderNotebookFolder", |a| {
            let files = render_folder(&entries(&a[0]), a[1]["decisions"] == true, at(&a[1]));
            files
                .into_iter()
                .map(|(path, text)| json!({ "path": path, "text": text }))
                .collect()
        });
    }

    #[test]
    fn a_copy_never_replaces_another() {
        let dir = tempfile::tempdir().unwrap();
        let at: Timestamp = "2026-12-26T18:00:00Z".parse().unwrap();
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            name(write_file(dir.path(), "a", at).unwrap()),
            "so-ghi-nho-27-12-2026.md"
        );
        assert_eq!(
            name(write_file(dir.path(), "b", at).unwrap()),
            "so-ghi-nho-27-12-2026-010000.md"
        );
        assert!(write_file(dir.path(), "c", at).is_err());
        let files = [
            ("README.md".to_owned(), "x".to_owned()),
            ("luan-diem/hpg.md".into(), "y".into()),
        ];
        let root = write_folder(dir.path(), &files, at).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("luan-diem").join("hpg.md")).unwrap(),
            "y"
        );
        // A file twice: refused half way, and nothing is left.
        let twice = [files[0].clone(), files[0].clone()];
        assert!(write_folder(dir.path(), &twice, at).is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }
}
