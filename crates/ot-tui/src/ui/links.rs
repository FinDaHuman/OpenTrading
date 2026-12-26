//! File paths a click opens (OSC 8). Only files that exist inside the workspace, and only types a program
//! shows: on Windows a click on a script would run it.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A cell carries its link as the number of the address, in the underline colour, which nothing else uses.
static URLS: LazyLock<Mutex<Vec<String>>> = LazyLock::new(Mutex::default);

/// An address that holds a control character stays plain text: it is written to the terminal as it is, where
/// such a character can end the link and start a code of its own (the clipboard's, for one).
pub fn style(style: Style, url: &str) -> Style {
    if url.chars().any(char::is_control) {
        return style;
    }
    let mut urls = URLS.lock().unwrap_or_else(PoisonError::into_inner);
    let at = urls.iter().position(|u| u == url).unwrap_or_else(|| {
        urls.push(url.to_owned());
        urls.len() - 1
    }) as u32
        + 1;
    style
        .underline_color(Color::Rgb((at >> 16) as u8, (at >> 8) as u8, at as u8))
        .add_modifier(Modifier::UNDERLINED)
}

pub fn url_of(color: Color) -> Option<String> {
    let Color::Rgb(r, g, b) = color else {
        return None;
    };
    let at = usize::from(r) << 16 | usize::from(g) << 8 | usize::from(b);
    URLS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(at.checked_sub(1)?)
        .cloned()
}

/// Whether the terminal takes them: by its name, as there is no question every terminal answers.
pub fn supported(env: impl Fn(&str) -> Option<String>) -> bool {
    match env("OPENTRADING_HYPERLINKS").as_deref() {
        Some("0") => return false,
        Some("1") => return true,
        _ => {}
    }
    let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
    let term = env("TERM").unwrap_or_default();
    let program = env("TERM_PROGRAM").unwrap_or_default();
    let vte = env("VTE_VERSION")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    set("WT_SESSION")
        || vte >= 5000
        || matches!(
            program.as_str(),
            "iTerm.app" | "WezTerm" | "ghostty" | "vscode" | "Hyper" | "Tabby"
        )
        || ["kitty", "alacritty", "foot"].iter().any(|t| term.contains(t))
}

const VIEWABLE: &str = " md markdown txt csv tsv json jsonl log yaml yml toml xml pdf png jpg jpeg gif webp svg xlsx xls docx pptx rs ts tsx ";

/// Finds the files that words of the transcript name.
#[derive(Debug, Default)]
pub struct Links {
    pub on: bool,
    roots: Vec<PathBuf>,
    known: HashMap<String, (Option<String>, Instant)>,
}

/// Without looking at the disk.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl Links {
    pub fn set_roots(&mut self, roots: impl IntoIterator<Item = String>) {
        let roots: Vec<PathBuf> = roots.into_iter().map(|r| plain(Path::new(&r))).collect();
        if roots != self.roots {
            self.known.clear();
            self.roots = roots;
        }
    }

    pub fn find(&mut self, word: &str) -> Option<String> {
        if !self.on {
            return None;
        }
        if let Some((found, at)) = self.known.get(word) {
            // A miss is kept a moment only: the file may be written next.
            if found.is_some() || at.elapsed() < Duration::from_secs(2) {
                return found.clone();
            }
        }
        if self.known.len() > 2000 {
            self.known.clear();
        }
        let found = self.look(word);
        self.known
            .insert(word.to_owned(), (found.clone(), Instant::now()));
        found
    }

    fn look(&self, word: &str) -> Option<String> {
        let drive = ot_base::re!(r"^[A-Za-z]:[\\/]").is_match(word);
        // A colon later on is an address, or a hidden stream of a program (x.exe::$DATA).
        if word.starts_with("//")
            || word.starts_with("\\\\")
            || word[if drive { 2 } else { 0 }..].contains(':')
        {
            return None;
        }
        let path = Path::new(word);
        let kind = path.extension()?.to_str()?.to_lowercase();
        if !VIEWABLE.contains(&format!(" {kind} ")) {
            return None;
        }
        let candidates: Vec<PathBuf> = if path.is_absolute() {
            vec![plain(path)]
        } else {
            self.roots.iter().map(|root| plain(&root.join(path))).collect()
        };
        let inside = |file: &PathBuf| self.roots.iter().any(|root| file.starts_with(root)) && file.is_file();
        let file = candidates.into_iter().find(inside)?;
        url::Url::from_file_path(file).ok().map(Into::into)
    }

    /// The same words, those that name a file as links.
    pub fn mark(&mut self, spans: Vec<Span<'static>>) -> Vec<Span<'static>> {
        if !self.on {
            return spans;
        }
        let path = ot_base::re!(
            r"(?:[A-Za-z]:[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\p{L}\p{N}_.+@-]+[\\/])*[\p{L}\p{N}_+@-][\p{L}\p{N}_.+@-]*\.[\p{L}\p{N}]{1,10}"
        );
        let mut out = Vec::with_capacity(spans.len());
        for span in spans {
            let (text, mut from) = (span.content.as_ref(), 0);
            for found in path.find_iter(text) {
                // Part of a longer word or an address stays as it is.
                let before = text[..found.start()].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || "_.:/\\@-".contains(c)) {
                    continue;
                }
                let Some(url) = self.find(found.as_str()) else {
                    continue;
                };
                if found.start() > from {
                    out.push(Span::styled(text[from..found.start()].to_owned(), span.style));
                }
                out.push(Span::styled(found.as_str().to_owned(), style(span.style, &url)));
                from = found.end();
            }
            if from == 0 {
                out.push(span);
            } else if from < text.len() {
                out.push(Span::styled(text[from..].to_owned(), span.style));
            }
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_files_a_click_can_show() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("dự án");
        std::fs::create_dir_all(root.join("báo cáo")).unwrap();
        for name in ["a.md", "chay.bat", "báo cáo/hpg.csv"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        std::fs::write(dir.path().join("ngoai.md"), "x").unwrap();
        let mut links = Links {
            on: true,
            ..Links::default()
        };
        links.set_roots([root.to_string_lossy().into_owned()]);
        assert!(links.find("a.md").unwrap().starts_with("file://"));
        assert!(links.find("./a.md").is_some());
        for word in [
            "chay.bat",
            "khong-co.md",
            "../ngoai.md",
            "a.md::$DATA",
            "\\\\may\\a.md",
            "//may/a.md",
            "https://x.vn/a.md",
        ] {
            assert_eq!(links.find(word), None, "{word}");
        }
        let marked = links.mark(vec![Span::raw("xem a.md và https://x.vn/a.md, b@a.md")]);
        let linked: Vec<&str> = marked
            .iter()
            .filter(|s| s.style.underline_color.is_some())
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(linked, ["a.md"]);
        assert_eq!(
            marked.iter().map(|s| s.content.as_ref()).collect::<String>(),
            "xem a.md và https://x.vn/a.md, b@a.md"
        );
        links.on = false;
        assert_eq!(links.find("a.md"), None);
        assert!(supported(|n| (n == "WT_SESSION").then(|| "1".into())) && !supported(|_| None));
    }
}
