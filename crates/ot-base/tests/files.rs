//! config-save.test.ts, safe-write.test.ts, paths.test.ts, and the recorded calls of config.ts and auth.ts.

#![allow(clippy::unwrap_used)] // helpers outside #[test] functions

use ot_base::config::{Config, MemoryChoice};
use ot_base::store::{Privacy, read_for_update, read_json, strip_bom, update_json};
use ot_base::{Home, auth};
use ot_golden::{check, is_undefined};
use serde_json::{Value, json};
use std::fs;
use std::thread;

fn home() -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path());
    (dir, home)
}

#[test]
fn concurrent_saves_of_different_keys_all_land() {
    let (_dir, home) = home();
    thread::scope(|s| {
        for i in 0..12 {
            let home = &home;
            s.spawn(move || Config::update(home, |c| drop(c.insert(format!("k{i}"), json!(i)))).unwrap());
        }
    });
    let config = Config::load(&home);
    assert!((0..12).all(|i| config.number(&format!("k{i}")) == Some(f64::from(i))));
}

#[test]
fn a_change_sees_the_config_inside_the_lock() {
    let (_dir, home) = home();
    thread::scope(|s| {
        for i in 0..8 {
            let home = &home;
            s.spawn(move || {
                Config::update(home, |c| {
                    let list = c.entry("approved").or_insert_with(|| json!([]));
                    list.as_array_mut().unwrap().push(json!(i));
                })
                .unwrap()
            });
        }
    });
    assert_eq!(
        Config::load(&home)
            .get("approved")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        8
    );
}

#[test]
fn reading_for_a_change_refuses_what_it_cannot_read() {
    let (dir, _) = home();
    let file = dir.path().join("x.json");
    assert!(read_for_update(&file).unwrap().is_empty());
    fs::write(&file, "\u{feff}{\"a\":1}").unwrap();
    assert_eq!(read_for_update(&file).unwrap()["a"], 1);
    for (text, why) in [
        ("{", "JSON lỗi"),
        ("[1]", "không phải object JSON"),
        ("null", "không phải object JSON"),
    ] {
        fs::write(&file, text).unwrap();
        let error = read_for_update(&file).unwrap_err().to_string();
        assert!(error.contains("x.json") && error.contains(why), "{error}");
    }
    assert!(read_for_update(dir.path()).is_err());
}

#[test]
fn a_broken_file_is_kept_and_does_not_block_the_next_save() {
    let (_dir, home) = home();
    fs::write(home.config_file(), "{ broken").unwrap();
    assert!(Config::update(&home, |c| drop(c.insert("model".into(), json!("m")))).is_err());
    assert_eq!(fs::read_to_string(home.config_file()).unwrap(), "{ broken");
    fs::write(home.config_file(), "{}").unwrap();
    Config::update(&home, |c| drop(c.insert("model".into(), json!("m")))).unwrap();
    assert_eq!(Config::load(&home).model(), Some("m"));

    fs::write(home.auth_file(), "{ broken").unwrap();
    assert!(auth::set_key(&home, "groq", "k").is_err());
    assert_eq!(fs::read_to_string(home.auth_file()).unwrap(), "{ broken");
}

#[test]
fn keys_are_trimmed_kept_apart_and_private() {
    let (_dir, home) = home();
    thread::scope(|s| {
        s.spawn(|| auth::set_key(&home, "groq", " one ").unwrap());
        s.spawn(|| auth::set_key(&home, "google", "two").unwrap());
    });
    assert_eq!(auth::stored_key(&home, "groq").as_deref(), Some("one"));
    assert_eq!(auth::stored_key(&home, "google").as_deref(), Some("two"));
    assert_eq!(auth::stored_providers(&home).len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(home.auth_file()).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn a_config_of_0_7_0_reads_and_keeps_unknown_keys_and_order() {
    let (_dir, home) = home();
    fs::copy(ot_golden::path("home-0.7.0/config.json"), home.config_file()).unwrap();
    let config = Config::load(&home);
    assert_eq!(
        (config.provider(), config.memory()),
        (Some("groq"), MemoryChoice::Notebook)
    );
    let before = fs::read_to_string(home.config_file()).unwrap();
    Config::update(&home, |c| drop(c.insert("model".into(), json!("m2")))).unwrap();
    let after = fs::read_to_string(home.config_file()).unwrap();
    assert_eq!(
        after,
        before.replacen("\"model\": \"m1\"", "\"model\": \"m2\"", 1)
    );
}

#[test]
fn wrong_types_mean_the_default() {
    let config = Config::from(
        json!({ "model": 5, "memory": "x", "ui": { "scrollSpeed": 3 }, "shell": { "sandbox": "yes" } }),
    );
    assert_eq!(
        (config.model(), config.memory(), config.shell_sandbox(false)),
        (None, MemoryChoice::None, false)
    );
    assert_eq!(config.number("ui.scrollSpeed"), Some(3.0));
    assert_eq!(Config::from(json!([1])), Config::default());
}

#[test]
fn update_returns_what_was_written() {
    let (dir, _) = home();
    let file = dir.path().join("deep").join("x.json");
    let written = update_json(&file, Privacy::Normal, |o| drop(o.insert("a".into(), json!(1)))).unwrap();
    assert_eq!(read_json(&file), Some(Value::Object(written)));
}

#[test]
fn recorded_calls() {
    let config = |args: &[Value]| Config::from(args[0].clone());
    check("core/config", "memoryChoiceOf", |a| {
        Ok(json!(if config(a).memory() == MemoryChoice::Notebook {
            "notebook"
        } else {
            "none"
        }))
    });
    check("core/config", "cardsSwitchOn", |a| {
        Ok(json!(config(a).cards_switch()))
    });
    check("core/config", "cardsEnabled", |a| {
        Ok(json!(config(a).cards_enabled()))
    });
    check("core/config", "cardsAutoSave", |a| {
        Ok(json!(config(a).cards_auto_save()))
    });
    check("core/config", "shellSandboxOn", |a| {
        let flag = a
            .get(1)
            .filter(|v| !is_undefined(v))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(json!(config(a).shell_sandbox(flag)))
    });
    check("core/auth", "maskKey", |a| {
        Ok(json!(auth::mask_key(a[0].as_str().unwrap())))
    });
    check("core/store", "stripBom", |a| {
        Ok(json!(strip_bom(a[0].as_str().unwrap())))
    });
}
