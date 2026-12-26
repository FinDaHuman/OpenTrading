//! A short line diff for the approval card: what a write will change, with two lines of context around each
//! change.

use crate::fs::text::split_lines;

/// One line of a diff as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
    /// Line number in the new file, or in the old one for a removed line.
    pub n: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Added,
    Removed,
    /// Lines left out between two hunks.
    Gap,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
}

const CONTEXT: usize = 2;
const MAX_CELLS: usize = 1_000_000;

/// Longest common subsequence when the table is small, else the old lines removed and the new ones added.
fn middle(a: &[&str], b: &[&str]) -> Vec<DiffKind> {
    use DiffKind::{Added, Removed, Same};
    if a.len() * b.len() > MAX_CELLS {
        return [vec![Removed; a.len()], vec![Added; b.len()]].concat();
    }
    let w = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i * w + j] = if a[i] == b[j] {
                table[(i + 1) * w + j + 1] + 1
            } else {
                table[(i + 1) * w + j].max(table[i * w + j + 1])
            };
        }
    }
    let (mut ops, mut i, mut j) = (Vec::new(), 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            ops.push(Same);
            (i, j) = (i + 1, j + 1);
        } else if table[(i + 1) * w + j] >= table[i * w + j + 1] {
            ops.push(Removed);
            i += 1;
        } else {
            ops.push(Added);
            j += 1;
        }
    }
    ops.extend(vec![Removed; a.len() - i]);
    ops.extend(vec![Added; b.len() - j]);
    ops
}

pub fn line_diff(before: &str, after: &str) -> Diff {
    let (a, b) = (split_lines(before), split_lines(after));
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let ends = a[head..].iter().rev().zip(b[head..].iter().rev());
    let tail = ends.take_while(|(x, y)| x == y).count();
    let mut ops = vec![DiffKind::Same; head];
    ops.extend(middle(&a[head..a.len() - tail], &b[head..b.len() - tail]));
    ops.extend(vec![DiffKind::Same; tail]);
    let (mut i, mut j) = (0, 0);
    let mut out = Diff::default();
    let mut full = Vec::with_capacity(ops.len());
    for kind in ops {
        let (text, n) = if kind == DiffKind::Removed {
            (a[i], i + 1)
        } else {
            (b[j], j + 1)
        };
        full.push(DiffLine {
            kind,
            text: text.into(),
            n: Some(n),
        });
        i += usize::from(kind != DiffKind::Added);
        j += usize::from(kind != DiffKind::Removed);
        out.added += usize::from(kind == DiffKind::Added);
        out.removed += usize::from(kind == DiffKind::Removed);
    }
    let changed = |k: usize| {
        let near = k.saturating_sub(CONTEXT)..(k + CONTEXT + 1).min(full.len());
        full[near].iter().any(|l| l.kind != DiffKind::Same)
    };
    for (k, line) in full.iter().enumerate() {
        if changed(k) {
            out.lines.push(line.clone());
        } else if out.lines.last().is_none_or(|l| l.kind != DiffKind::Gap) {
            out.lines.push(DiffLine {
                kind: DiffKind::Gap,
                text: String::new(),
                n: None,
            });
        }
    }
    if out.added + out.removed == 0 {
        out.lines.clear();
    }
    out
}

/// A brand-new file: every line added.
pub fn new_file_diff(content: &str) -> Diff {
    let line = |(k, text): (usize, &str)| DiffLine {
        kind: DiffKind::Added,
        text: text.into(),
        n: Some(k + 1),
    };
    let lines: Vec<DiffLine> = split_lines(content).into_iter().enumerate().map(line).collect();
    Diff {
        added: lines.len(),
        lines,
        removed: 0,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn old(diff: &Diff) -> Value {
        let line = |l: &DiffLine| {
            let kind = match l.kind {
                DiffKind::Same => " ",
                DiffKind::Added => "+",
                DiffKind::Removed => "-",
                DiffKind::Gap => "…",
            };
            let mut out = json!({ "kind": kind, "text": l.text });
            if let Some(n) = l.n {
                out["n"] = n.into();
            }
            out
        };
        json!({ "lines": diff.lines.iter().map(line).collect::<Vec<_>>(), "added": diff.added, "removed": diff.removed })
    }

    #[test]
    fn as_before() {
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        ot_golden::check_plain("core/fs/diff", "lineDiff", |a| {
            old(&line_diff(&text(&a[0]), &text(&a[1])))
        });
        ot_golden::check_plain("core/fs/diff", "newFileDiff", |a| {
            old(&new_file_diff(&text(&a[0])))
        });
    }
}
