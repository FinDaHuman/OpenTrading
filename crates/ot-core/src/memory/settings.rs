//! What config.json says about memory.

use ot_base::config::Config;
use ot_base::paths::Home;
use serde_json::{Value, json};

/// Whether the notebook is on. The memory of early versions ("file") was removed and is read as the notebook;
/// anything else is off.
pub fn notebook_on(config: &Config) -> bool {
    matches!(config.str("memory.provider"), Some("notebook" | "file"))
}

/// Suggestion cards: with the notebook, unless switched off.
pub fn cards_on(config: &Config) -> bool {
    notebook_on(config) && config.flag("memory.cards") != Some(false)
}

/// A constraint or style card whose rule is the user's own words of the turn is saved at once. A rule the model
/// reworded, and every lesson card, still waits for the user.
pub fn cards_auto_save(config: &Config) -> bool {
    config.flag("memory.cardsAutoSave") == Some(true)
}

/// Writes a config that still names the removed memory back as the notebook, and returns the notice to show
/// once. The old files are never touched.
pub fn migrate_legacy(home: &Home) -> Option<String> {
    if Config::load(home).str("memory.provider") != Some("file") {
        return None;
    }
    let folder = home.dir().join("memory");
    let entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
    let files = entries
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .count();
    let place = if files == 0 {
        String::new()
    } else {
        format!(
            " {files} ghi chú cũ vẫn nằm nguyên ở {}; muốn dùng tiếp thì chép sang bằng /nho (ràng buộc, cách trình bày) hoặc /baihoc.",
            folder.display()
        )
    };
    let saved = Config::update(home, |config| {
        let memory = config.entry("memory").or_insert_with(|| json!({}));
        if let Value::Object(memory) = memory {
            memory.insert("provider".into(), "notebook".into());
        }
    });
    Some(match saved {
        Ok(_) => format!(
            "Memory cũ đã được gỡ; OpenTrading chuyển sang Sổ ghi nhớ (xem, sửa bằng /memory; lưu bằng /nho, /luandiem, /baihoc).{place}"
        ),
        Err(e) => format!(
            "Memory cũ đã được gỡ; lần này dùng Sổ ghi nhớ nhưng chưa ghi được cấu hình ({e}), lần sau sẽ thử lại.{place}"
        ),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_removed_memory_becomes_the_notebook() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        let write = |v: Value| std::fs::write(dir.path().join("config.json"), v.to_string()).unwrap();
        let state = || {
            let c = Config::load(&home);
            (notebook_on(&c), cards_on(&c), cards_auto_save(&c))
        };
        assert_eq!((state(), migrate_legacy(&home)), ((false, false, false), None));
        write(json!({ "memory": { "provider": "notebook", "cards": false, "cardsAutoSave": true } }));
        assert_eq!((state(), migrate_legacy(&home)), ((true, false, true), None));
        write(json!({ "memory": { "provider": "file", "cards": true }, "khac": 1 }));
        std::fs::create_dir(dir.path().join("memory")).unwrap();
        std::fs::write(dir.path().join("memory").join("a.md"), "x").unwrap();
        assert_eq!(state(), (true, true, false));
        assert!(migrate_legacy(&home).unwrap().contains(" 1 ghi chú cũ"));
        assert_eq!((migrate_legacy(&home), state()), (None, (true, true, false)));
        assert_eq!(Config::load(&home).get("khac"), Some(&json!(1)));
    }
}
