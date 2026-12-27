//! Files the user's other choices live in: none is ever replaced when it cannot be read, and two windows saving
//! at once both land.
#![allow(clippy::unwrap_used)]

use ot_base::paths::Home;
use ot_core::folder_trust::FolderTrust;
use ot_core::model_prefs::{ModelPrefs, ModelRef};
use ot_mcp::secrets::set_secret;
use ot_mcp::trust::TrustStore;

const BROKEN: &str = "{ hỏng";

#[test]
fn a_file_that_cannot_be_read_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path());
    let prefs = ModelPrefs {
        favorite: Vec::new(),
        recent: vec![ModelRef {
            provider: "groq".into(),
            model: "m".into(),
        }],
    };
    type Save<'a> = Box<dyn Fn() -> bool + 'a>;
    let saves: [(&str, Save); 4] = [
        (
            "mcp-auth.json",
            Box::new(|| set_secret(&home, "TOKEN", Some("x")).is_ok()),
        ),
        (
            "mcp-trust.json",
            Box::new(|| TrustStore::new(&home).trust("k").is_ok()),
        ),
        (
            "folder-trust.json",
            Box::new(|| FolderTrust::new(&home).trust(dir.path(), true).is_ok()),
        ),
        ("model.json", Box::new(|| prefs.save(&home).is_ok())),
    ];
    for (name, save) in &saves {
        let file = dir.path().join(name);
        std::fs::write(&file, BROKEN).unwrap();
        assert!(!save(), "{name}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), BROKEN, "{name}");
        std::fs::remove_file(&file).unwrap();
        assert!(save(), "{name}");
    }
}

#[test]
fn secrets_saved_at_once_all_land() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path());
    std::thread::scope(|s| {
        for name in ["A", "B", "C"] {
            let home = &home;
            s.spawn(move || set_secret(home, name, Some(name)).unwrap());
        }
    });
    let saved = std::fs::read_to_string(dir.path().join("mcp-auth.json")).unwrap();
    assert!(
        ["A", "B", "C"]
            .iter()
            .all(|n| saved.contains(&format!("\"{n}\""))),
        "{saved}"
    );
}
