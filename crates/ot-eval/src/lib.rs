//! Measuring the harness: question sets through the real agent loop, traced and scored; ultradesk against one
//! agent; the auto-mode reviewer; tool and skill routing. Everything that calls a model needs `--yes`.

pub mod auto;
pub mod cassette;
pub mod desk;
pub mod ledger;
pub mod routing;
pub mod runner;
pub mod scoring;
pub mod shell;
pub mod trace;
pub mod unattended;

use std::path::PathBuf;

/// Files kept with the source.
pub fn fixture(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    name.split('/')
        .fold(root.join("tests").join("fixtures"), |path, part| path.join(part))
}

pub fn read(file: &std::path::Path) -> Result<String, String> {
    std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))
}

pub fn percent(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "-".into();
    }
    format!("{:.0}% ({part}/{whole})", 100.0 * part as f64 / whole as f64)
}
