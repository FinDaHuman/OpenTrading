//! What a public repository must keep true, whoever edits it.
#![allow(clippy::unwrap_used)]

use crate::root;
use crate::targets::TARGETS;
use ot_base::{look, re};
use std::path::{Path, PathBuf};

fn files(dir: &Path, kinds: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files(&path, kinds));
        } else if path.extension().is_some_and(|e| kinds.iter().any(|k| e == *k)) {
            out.push(path);
        }
    }
    out
}

fn text(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap()
}

/// Links of a page to files beside it, code blocks left out.
fn dead_links(page: &Path) -> (usize, Vec<String>) {
    let text = std::fs::read_to_string(page).unwrap();
    let text = re!(r"```[\s\S]*?```").replace_all(&text, "");
    let links = re!(r"\]\(([^)\s#]+)")
        .captures_iter(&text)
        .map(|m| m[1].to_owned());
    let links: Vec<String> = links.filter(|l| !re!(r"^[A-Za-z]+:").is_match(l)).collect();
    let is_dead = |link: &&String| !page.parent().unwrap().join(link.replace("%20", " ")).exists();
    let dead = links
        .iter()
        .filter(is_dead)
        .map(|link| format!("{} -> {link}", page.display()));
    (links.len(), dead.collect())
}

#[test]
fn every_link_between_pages_leads_somewhere() {
    let mut pages = files(&root().join("handbook"), &["md"]);
    assert!(pages.len() > 10);
    pages.extend(files(&root().join("docs"), &["md"]));
    pages.extend(["README.md", "README.en.md", "CONTRIBUTING.md", "SECURITY.md"].map(|n| root().join(n)));
    let checked: Vec<_> = pages.iter().map(|p| dead_links(p)).collect();
    assert!(checked.iter().map(|c| c.0).sum::<usize>() > 10);
    let dead: Vec<String> = checked.into_iter().flat_map(|c| c.1).collect();
    assert!(dead.is_empty(), "{dead:#?}");
}

/// Comments and docs may compare behaviour with Claude Code, never cite its internal source, and never carry a
/// developer's own folders.
#[test]
fn nothing_private_in_the_tree() {
    let kinds = [
        "rs", "md", "json", "yml", "yaml", "py", "toml", "cjs", "sh", "ps1",
    ];
    let dirs = [
        "crates",
        "tests",
        "scripts",
        "prompts",
        "agents",
        "skills",
        "docs",
        "handbook",
        "examples",
        "resources",
        ".github",
    ];
    let mut all: Vec<PathBuf> = dirs.iter().flat_map(|d| files(&root().join(d), &kinds)).collect();
    all.extend(
        std::fs::read_dir(root())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "md")),
    );
    let mut found = Vec::new();
    for file in all
        .iter()
        .filter(|f| !f.ends_with(Path::new("src").join("repo.rs")))
    {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            // Public names the rules below would catch.
            let line = ["mcpServers", "ultracode", "ultradesk"]
                .iter()
                .fold(line.to_owned(), |l, word| l.replace(word, ""));
            let mut bad = re!(r"\bCLAUDE_CODE_[A-Z0-9_]+|(?i)\b[A-Z]:[\\/]VsCode[\\/]").is_match(&line);
            // What follows the name is what the line says of it: a source file or folder, a symbol, a constant.
            if let Some(at) = line.find("Claude Code") {
                let rest = &line[at..];
                bad |= re!(r"\b[\w./*-]+\.tsx?\b|\b(components|services|utils)/|\b[A-Z][A-Z0-9]*_[A-Z0-9_]+\b|\b[A-Z]\w+(Tool|Dialog|Footer)\b").is_match(rest);
                bad |= look!(r"\b[a-z]+([A-Z][a-z0-9]+)+\b").is_match(rest);
            }
            if bad {
                found.push(format!("{}:{}", file.display(), i + 1));
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn installers_run_where_the_repository_is_not() {
    let (ps1, sh) = (text("install.ps1"), text("install.sh"));
    // PowerShell 5.1 reads a file without BOM in the ANSI code page.
    assert!(ps1.is_ascii());
    // Under `irm | iex` it would close the user's window.
    assert!(
        !ps1.lines()
            .filter(|l| !l.trim().starts_with('#'))
            .any(|l| re!(r"\bexit\b").is_match(l))
    );
    for target in TARGETS.iter().filter(|t| t.name.starts_with("windows")) {
        assert!(ps1.contains(&format!("\"{}\"", target.name)), "{}", target.name);
    }
    assert!(ps1.contains("$asset = \"opentrading-$target.zip\""));
    assert!(
        sh.contains("asset=\"opentrading-$name.tar.gz\"") && sh.contains("asset=\"opentrading-$name.zip\"")
    );
    assert!(sh.starts_with("#!/usr/bin/env bash\n") && sh.contains("set -euo pipefail"));
}
