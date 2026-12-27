//! `read_file`: what the user hands over by path (a broker's PDF report, an Excel export, notes, a
//! screenshot), and the agent's own files before editing them. Text comes back numbered like `cat -n`, a
//! folder as a listing, PDFs page by page, images as images.

use super::blocking;
use crate::fs::documents;
use crate::fs::office::csv_row;
use crate::fs::state::{FileState, ReadRange, hash_bytes};
use crate::fs::text::{decode, is_binary, split_lines};
use crate::fs::workspace::Workspace;
use crate::tool_schema;
use crate::tools::def::{Image, Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ot_base::js::{self, locale_compare};
use ot_base::re;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const MAX_LINES: usize = 2000;
const MAX_LINE_CHARS: usize = 2000;
const MAX_TEXT_CHARS: usize = 60_000;
/// Larger text files are refused whole: grep_files finds the part to read.
const MAX_TEXT_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 3_750_000;
const MAX_PDF_BYTES: u64 = 100 * 1024 * 1024;
const MAX_DIR_ENTRIES: usize = 500;
const PDF_DEFAULT_PAGES: usize = 10;
const PDF_MAX_PAGES: usize = 20;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ReadOptions {
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub pages: Option<String>,
    pub sheet: Option<String>,
    /// A smaller character cap, for files the user @-attached. Not in the tool's schema.
    #[serde(skip)]
    pub max_chars: Option<usize>,
    /// The end of the turn also ends the reading of a big document.
    #[serde(skip)]
    pub stop: CancellationToken,
}

/// `"3"`, `"1-5"`, `"2,4-6"` → sorted 1-based page numbers.
fn parse_pages(spec: &str, total: usize) -> Result<Vec<usize>, String> {
    let mut pages = BTreeSet::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let m = re!(r"^([0-9]+)(?:\s*-\s*([0-9]+))?$").captures(part);
        let m = m.ok_or_else(|| format!("Invalid pages \"{spec}\" (e.g. \"3\", \"1-5\", \"2,4-6\")."))?;
        let number = |i: usize| {
            m.get(i)
                .map(|n| n.as_str().parse::<usize>().unwrap_or(usize::MAX))
        };
        let from = number(1).unwrap_or(0);
        let to = number(2).unwrap_or(from);
        if from < 1 || to < from {
            return Err(format!("Invalid pages \"{spec}\"."));
        }
        pages.extend(from..=to.min(total));
    }
    if pages.is_empty() {
        Err(format!("The PDF has only {total} pages."))
    } else {
        Ok(pages.into_iter().collect())
    }
}

fn read_pdf(
    name: &str,
    bytes: &[u8],
    spec: Option<&str>,
    stop: &CancellationToken,
) -> Result<String, String> {
    let text = documents::pdf(bytes, stop).map_err(|e| format!("Could not read PDF {name}: {e}"))?;
    let total = text.len();
    if total == 0 {
        return Err(format!("Could not read PDF {name}: no pages were found in it."));
    }
    let spec = spec.map(str::trim).filter(|s| !s.is_empty());
    let wanted = match spec {
        Some(spec) => parse_pages(spec, total)?,
        None => (1..=total.min(PDF_DEFAULT_PAGES)).collect(),
    };
    if wanted.len() > PDF_MAX_PAGES {
        return Err(format!(
            "At most {PDF_MAX_PAGES} pages per call; split pages over several calls."
        ));
    }
    let pages: Vec<String> = wanted
        .iter()
        .map(|p| {
            let text = re!(r"[ \t]+\n").replace_all(&text[p - 1], "\n");
            re!(r"\n{2,}").replace_all(text.trim(), "\n").into_owned()
        })
        .collect();
    let (first, last) = (
        wanted.first().copied().unwrap_or(0),
        wanted.last().copied().unwrap_or(0),
    );
    let list = |pages: &[usize]| pages.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
    let shown = match wanted.len() {
        1 => first.to_string(),
        n if last - first + 1 == n => format!("{first}–{last}"),
        _ => format!("{first}–{last} ({})", list(&wanted)),
    };
    let mut head = vec![format!("PDF {name} · {total} pages · showing page {shown}")];
    if pages.iter().map(|p| js::len(p)).sum::<usize>() < 50 * wanted.len() {
        head.push("These pages have almost no text layer (a scan): their content cannot be read. Ask the user for a screenshot of the pages needed or a version with text.".into());
    }
    if spec.is_none() && total > wanted.len() {
        let next = wanted.len() + 1;
        head.push(format!(
            "{} pages left; continue with pages, e.g. pages=\"{next}-{}\".",
            total - wanted.len(),
            total.min(wanted.len() + PDF_DEFAULT_PAGES)
        ));
    }
    let body: Vec<String> = wanted
        .iter()
        .zip(&pages)
        .map(|(n, text)| format!("--- Trang {n} ---\n{text}"))
        .collect();
    Ok(format!("{}\n\n{}", head.join("\n"), body.join("\n\n")))
}

fn list_dir(dir: &Path) -> Result<String, String> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("Could not read directory {}: {e}", dir.display()))?;
    let mut names: Vec<(bool, String)> = entries
        .flatten()
        .map(|e| {
            (
                !e.file_type().is_ok_and(|t| t.is_dir()),
                e.file_name().to_string_lossy().into_owned(),
            )
        })
        .collect();
    // Folders first.
    names.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| locale_compare(&a.1, &b.1)));
    let folders = names.iter().filter(|(file, _)| !file).count();
    let mut lines = vec![
        format!(
            "Directory {} · {folders} directories, {} files",
            dir.display(),
            names.len() - folders
        ),
        String::new(),
    ];
    lines.extend(
        names
            .iter()
            .take(MAX_DIR_ENTRIES)
            .map(|(file, name)| if *file { name.clone() } else { format!("{name}/") }),
    );
    if names.len() > MAX_DIR_ENTRIES {
        lines.extend([
            String::new(),
            format!(
                "({} more entries; filter with glob_files)",
                names.len() - MAX_DIR_ENTRIES
            ),
        ]);
    }
    if names.is_empty() {
        lines.push("(empty directory)".into());
    }
    Ok(lines.join("\n"))
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let best = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(corner + usize::from(x != *y));
            corner = std::mem::replace(&mut row[j + 1], best);
        }
    }
    row[b.len()]
}

/// Up to three names in the same folder that look like the missing one (a typo, another extension).
fn near_names(file: &Path) -> Vec<String> {
    let stem = |name: &str| re!(r"\.[^.]+$").replace(&name.to_lowercase(), "").into_owned();
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return Vec::new();
    };
    let want = stem(&name.to_string_lossy());
    let distance = |name: &str| {
        let stem = stem(name);
        // ".gitignore" has an empty stem: it would "contain" every name.
        let inside = !stem.is_empty() && !want.is_empty() && (stem.contains(&want) || want.contains(&stem));
        if inside { 0 } else { edit_distance(&stem, &want) }
    };
    let names = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned());
    let mut near: Vec<(usize, String)> = names.map(|n| (distance(&n), n)).collect();
    near.retain(|(d, _)| *d <= (want.chars().count() * 3 / 10).max(2));
    near.sort();
    near.into_iter()
        .take(3)
        .map(|(_, n)| dir.join(n).display().to_string())
        .collect()
}

struct Numbered {
    body: String,
    last: usize,
    /// Some line shown was too long and lost its end.
    cut: bool,
}

/// Numbered lines from `offset` (1-based), at most `limit` lines and `max` characters.
fn number_lines<T: AsRef<str>>(lines: &[T], offset: usize, limit: usize, max: usize) -> Numbered {
    let mut out: Vec<String> = Vec::new();
    let (mut chars, mut cut) = (0, false);
    for (i, line) in lines.iter().enumerate().skip(offset - 1).take(limit) {
        let line = line.as_ref();
        let len = js::len(line);
        let row = if len > MAX_LINE_CHARS {
            format!(
                "{}\t{}… (line cut, {len} characters long)",
                i + 1,
                js::head(line, MAX_LINE_CHARS)
            )
        } else {
            format!("{}\t{line}", i + 1)
        };
        let size = js::len(&row) + 1;
        if !out.is_empty() && chars + size > max {
            break;
        }
        chars += size;
        cut |= len > MAX_LINE_CHARS;
        out.push(row);
    }
    Numbered {
        last: offset - 1 + out.len(),
        body: out.join("\n"),
        cut,
    }
}

fn numbered<T: AsRef<str>>(lines: &[T], options: &ReadOptions) -> (usize, Numbered) {
    let offset = options.offset.unwrap_or(1).max(1);
    let limit = options.limit.unwrap_or(MAX_LINES).max(1);
    (
        offset,
        number_lines(lines, offset, limit, options.max_chars.unwrap_or(MAX_TEXT_CHARS)),
    )
}

/// Numbered rows of a converted file, with the same paging note as text files.
fn paged<T: AsRef<str>>(label: &str, lines: &[T], options: &ReadOptions) -> Result<String, String> {
    let total = lines.len();
    if total == 0 {
        return Ok(format!("{label} · empty."));
    }
    let (first, shown) = numbered(lines, options);
    if first > total {
        return Err(format!("offset {first} is past the number of lines ({total})."));
    }
    let last = shown.last;
    let range = if first == 1 && last == total {
        String::new()
    } else {
        format!(" · showing lines {first}–{last}")
    };
    Ok(format!(
        "{label} · {total} lines{range}\n{}{}",
        shown.body,
        rest(total, last)
    ))
}

fn rest(total: usize, last: usize) -> String {
    if last < total {
        format!(
            "\n\n({} lines left; continue with offset={})",
            total - last,
            last + 1
        )
    } else {
        String::new()
    }
}

/// One sheet as CSV rows numbered like Excel rows; the other sheets are listed.
fn read_sheet(name: &str, bytes: &[u8], options: &ReadOptions) -> Result<String, String> {
    let book = documents::xlsx(bytes, options.sheet.as_deref(), &options.stop)
        .map_err(|e| format!("Could not read {name}: {e}"))?;
    let Some((sheet, _)) = book.sheets.get(book.index) else {
        return Ok(format!("Excel {name} · no sheets."));
    };
    let width = book.rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut head = format!(
        "Excel {name} · sheet \"{sheet}\" · {width} columns (as CSV; the number at the start of each line is the Excel row number; values are raw numbers, not the displayed format: a percentage cell is a fraction, 0.12 = 12%; a date may be an Excel serial number, 45658 = 2025-01-01)"
    );
    if book.sheets.len() > 1 {
        let one = |(i, (name, rows)): (usize, &(String, usize))| {
            format!(
                "{}. {name} ({rows} rows){}",
                i + 1,
                if i == book.index { " ← reading" } else { "" }
            )
        };
        let list: Vec<String> = book.sheets.iter().enumerate().map(one).collect();
        head += &format!(
            "\nSheets: {}; pick another with the sheet parameter.",
            list.join(" · ")
        );
    }
    paged(
        &head,
        &book.rows.iter().map(|r| csv_row(r)).collect::<Vec<_>>(),
        options,
    )
}

/// Reads any file or folder. `state`: remembers what was shown, for the edit tools.
pub fn read_path(file: &Path, options: &ReadOptions, state: Option<&FileState>) -> Result<Reply, String> {
    let name = file.display().to_string();
    let Ok(info) = fs::metadata(file) else {
        let near = near_names(file);
        let near = if near.is_empty() {
            String::new()
        } else {
            format!(" Did you mean: {}?", near.join(" · "))
        };
        return Err(format!("No file or directory {name}.{near}"));
    };
    if info.is_dir() {
        return list_dir(file).map(Reply::from);
    }
    let (kb, mb) = (
        |n: u64| (n as f64 / 1024.0).round(),
        |n: u64| (n as f64 / 1024.0 / 1024.0).round(),
    );
    let size = info.len();
    let bytes = || fs::read(file).map_err(|e| format!("Could not read {name}: {e}"));
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let image = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(media_type) = image {
        if size > MAX_IMAGE_BYTES {
            return Err(format!(
                "Image {name} is {} KB, over {} KB: ask the user to shrink or crop it.",
                kb(size),
                kb(MAX_IMAGE_BYTES)
            ));
        }
        let images = vec![Image {
            data: BASE64_STANDARD.encode(bytes()?),
            media_type: media_type.into(),
        }];
        return Ok(Reply {
            output: format!("Image {name} ({} KB).", kb(size)),
            images,
            ..Reply::default()
        });
    }
    match ext.as_str() {
        "pdf" if size > MAX_PDF_BYTES => return Err(format!("PDF {name} is too large ({} MB).", mb(size))),
        "pdf" => return read_pdf(&name, &bytes()?, options.pages.as_deref(), &options.stop).map(Reply::from),
        "xlsx" | "xlsm" if size > MAX_TEXT_BYTES => {
            return Err(format!("Excel file {name} is too large ({} MB).", mb(size)));
        }
        "xlsx" | "xlsm" => return read_sheet(&name, &bytes()?, options).map(Reply::from),
        "docx" if size > MAX_TEXT_BYTES => {
            return Err(format!("Word file {name} is too large ({} MB).", mb(size)));
        }
        "docx" => {
            let text = documents::docx(&bytes()?, &options.stop)
                .map_err(|e| format!("Could not read {name}: {e}"))?;
            return paged(
                &format!("Word {name}"),
                &text.split('\n').collect::<Vec<_>>(),
                options,
            )
            .map(Reply::from);
        }
        "xls" | "doc" => {
            let to = if ext == "xls" {
                ".xlsx or .csv"
            } else {
                ".docx or .pdf"
            };
            return Err(format!(
                ".{ext} is an old (binary) Office format that cannot be read yet. Ask the user to save it as {to}."
            ));
        }
        _ => {}
    }
    if size > MAX_TEXT_BYTES {
        return Err(format!(
            "File {name} is too large ({} MB) to read whole: find the part you need with grep_files, then read it with offset/limit.",
            mb(size)
        ));
    }
    let bytes = bytes()?;
    if is_binary(file, &bytes) {
        return Err(format!(
            "{name} is a binary file that read_file cannot read (it reads text, CSV, JSON, Markdown, HTML, PDF, images)."
        ));
    }
    let text = decode(&bytes).text;
    let lines = split_lines(&text);
    let record = |full, range| {
        if let Some(state) = state {
            state.record(file, hash_bytes(&bytes), full, range);
        }
    };
    if lines.is_empty() {
        record(true, None);
        return Ok(format!("{name} · empty file.").into());
    }
    let (first, shown) = numbered(&lines, options);
    if first > lines.len() {
        return Err(format!(
            "offset {first} is past the file's line count ({}).",
            lines.len()
        ));
    }
    let last = shown.last;
    let whole = first == 1 && last == lines.len();
    // A cut line hid part of the file: it was not fully read, however the pages add up.
    record(
        whole && !shown.cut,
        (!shown.cut).then_some(ReadRange {
            first,
            last,
            lines: lines.len(),
        }),
    );
    let range = if whole {
        String::new()
    } else {
        format!(" · showing lines {first}–{last}")
    };
    let note = if shown.cut {
        "\n\n(Some lines were cut: the whole file has not been seen, so write_file cannot overwrite it; edit the exact place with edit_file.)"
    } else {
        ""
    };
    Ok(format!(
        "{name} · {} lines{range}\n{}{}{note}",
        lines.len(),
        shown.body,
        rest(lines.len(), last)
    )
    .into())
}

struct ReadFile {
    workspace: Arc<Workspace>,
    state: Arc<FileState>,
}

pub fn read_file(workspace: Arc<Workspace>, state: Arc<FileState>) -> ToolDef {
    let def = ToolDef::new(
        "read_file",
        "Reads a file or directory on the machine (absolute path or relative to the workspace). Text comes back line by line with line numbers (at most 2000; continue with offset/limit); .xlsx as CSV per sheet; .docx as markdown; PDF as text per page (pages, at most 20 per call); images as images. Use when the user mentions a file or directory. Not for URLs (use web_fetch). Files holding keys need the user's permission.",
        tool_schema!("read_file"),
        ReadFile { workspace, state },
    );
    ToolDef {
        max_output: MAX_TEXT_CHARS + 2_000,
        ..def
    }
}

#[async_trait]
impl Tool for ReadFile {
    // Secrets would reach the model's provider once read; network paths leak the user's NTLM hash. Both ask
    // first, per exact path.
    fn ask_for(&self, input: &Value) -> Option<String> {
        self.workspace.read_scope(&self.subject(input)?)
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn subject(&self, input: &Value) -> Option<String> {
        Some(self.workspace.resolve(input["path"].as_str()?))
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        let more = match (
            input["pages"].as_str().filter(|p| !p.is_empty()),
            input["offset"].as_u64(),
        ) {
            (Some(pages), _) => format!(" · trang {pages}"),
            (None, Some(offset)) => format!(" · từ dòng {offset}"),
            _ => String::new(),
        };
        Some(format!("read_file {}{more}", input["path"].as_str()?))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let file = self.subject(&input).ok_or("path is missing")?;
        let options = ReadOptions {
            stop: ctx.cancel,
            ..ReadOptions::deserialize(&input).map_err(|e| e.to_string())?
        };
        let state = self.state.clone();
        blocking(move || read_path(Path::new(&file), &options, Some(&state))).await
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/tools/fs/read";
        let size = |v: &Value| v.as_u64().unwrap() as usize;
        check_plain(module, "parsePages", |a| {
            match parse_pages(a[0].as_str().unwrap(), size(&a[1])) {
                Ok(pages) => json!(pages),
                Err(error) => error.into(),
            }
        });
        check_plain(module, "numberLines", |a| {
            let lines: Vec<String> = serde_json::from_value(a[0].clone()).unwrap();
            let got = number_lines(
                &lines,
                size(&a[1]),
                size(&a[2]),
                a.get(3).filter(|v| v.is_number()).map_or(MAX_TEXT_CHARS, size),
            );
            json!({ "body": got.body, "first": a[1], "last": got.last, "cut": got.cut })
        });
    }

    #[test]
    fn every_kind_of_file() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let file = dir.path().join(name);
            fs::write(&file, bytes).unwrap();
            file
        };
        let state = FileState::default();
        let read =
            |file: &Path, options: ReadOptions| read_path(file, &options, Some(&state)).map(|r| r.output);
        let text = write("Bao-cao.md", "một\nhai\nba\n".as_bytes());
        let page = ReadOptions {
            offset: Some(2),
            limit: Some(1),
            ..ReadOptions::default()
        };
        assert!(
            read(&text, page)
                .unwrap()
                .ends_with("3 lines · showing lines 2–2\n2\thai\n\n(1 lines left; continue with offset=3)")
        );
        assert!(!state.get(&text).unwrap().full);
        assert!(
            read(&text, ReadOptions::default())
                .unwrap()
                .ends_with("· 3 lines\n1\tmột\n2\thai\n3\tba")
        );
        assert!(state.get(&text).unwrap().full);
        assert!(
            read(
                &text,
                ReadOptions {
                    offset: Some(9),
                    ..ReadOptions::default()
                }
            )
            .unwrap_err()
            .contains("past the file's line count (3)")
        );
        assert!(
            read(&dir.path().join("bao-cao.txt"), ReadOptions::default())
                .unwrap_err()
                .contains("Did you mean")
        );
        let long = write("dai.txt", "x".repeat(3000).as_bytes());
        assert!(
            read(&long, ReadOptions::default())
                .unwrap()
                .contains("write_file cannot overwrite it")
                && !state.get(&long).unwrap().full
        );
        assert!(
            read(&write("a.bin2", b"a\0"), ReadOptions::default())
                .unwrap_err()
                .contains("binary")
        );
        assert!(
            read(&write("a.xls", b"a"), ReadOptions::default())
                .unwrap_err()
                .contains(".xlsx or .csv")
        );
        fs::create_dir(dir.path().join("con")).unwrap();
        assert!(
            read(dir.path(), ReadOptions::default())
                .unwrap()
                .contains("1 directories, 4 files\n\ncon/\na.bin2")
        );
        let image = read_path(&write("a.PNG", b"abc"), &ReadOptions::default(), None).unwrap();
        assert_eq!(
            (image.images[0].media_type.as_str(), image.images[0].data.as_str()),
            ("image/png", "YWJj")
        );
    }

    #[test]
    fn a_vietnamese_pdf() {
        let pdf = include_bytes!("../../../tests/files/bao-cao.pdf");
        let read_pdf = |name, bytes: &[u8], spec| read_pdf(name, bytes, spec, &CancellationToken::new());
        let text = read_pdf("a.pdf", pdf, None).unwrap();
        assert!(
            text.starts_with("PDF a.pdf · 2 pages · showing page 1–2"),
            "{text}"
        );
        assert!(
            text.contains("Lợi nhuận ròng 7.800 9.100")
                && text.contains("--- Trang 2 ---\nTrang hai: khuyến nghị NẮM GIỮ")
        );
        assert!(
            read_pdf("a.pdf", pdf, Some("2"))
                .unwrap()
                .contains("showing page 2\n")
        );
        assert!(read_pdf("a.pdf", b"khong", None).is_err());
    }
}
