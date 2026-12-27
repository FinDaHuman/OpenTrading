//! file-lock.test.ts, plus several processes at once: this test binary runs itself as the other process.

#![allow(clippy::unwrap_used)] // helpers outside #[test] functions

use ot_base::lock::{HeldLock, LockError, LockOptions};
use ot_base::store::{Privacy, StoreError, write_json};
use serde_json::{Value, json};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn options(timeout: u64, stale: u64, refresh: u64) -> LockOptions {
    LockOptions {
        timeout: ms(timeout),
        stale: ms(stale),
        refresh: ms(refresh),
    }
}
fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data.json");
    let lock = dir.path().join("data.json.lock");
    (dir, file, lock)
}
fn age(file: &Path, by: Duration) {
    let handle = fs::File::options().write(true).open(file).unwrap();
    handle.set_modified(SystemTime::now() - by).unwrap();
}
/// The pid of a process that has ended.
fn dead_pid() -> u32 {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child.wait().unwrap();
    child.id()
}

/// Not a test of its own: the other process of the tests below.
#[test]
fn contender() {
    let Ok(job) = std::env::var("OT_LOCK_CONTENDER") else {
        return;
    };
    let job: Value = serde_json::from_str(&job).unwrap();
    let file = PathBuf::from(job["file"].as_str().unwrap());
    let inside = file.with_extension("inside");
    let lock = HeldLock::acquire(&file, options(20_000, 400, 50)).unwrap();
    // create_new fails when another process is inside at the same time.
    fs::File::create_new(&inside).expect("two processes inside the lock at once");
    if job["die"] == true {
        sleep(ms(60_000));
    }
    sleep(ms(job["hold"].as_u64().unwrap()));
    let done = file.with_extension("log");
    let log = fs::read_to_string(&done).unwrap_or_default();
    lock.assert_held().unwrap();
    fs::write(&done, log + "x").unwrap();
    fs::remove_file(&inside).unwrap();
}
fn spawn_contender(file: &Path, job: Value) -> Child {
    let mut job = job;
    job["file"] = json!(file);
    Command::new(std::env::current_exe().unwrap())
        .args(["contender", "--exact", "--nocapture"])
        .env("OT_LOCK_CONTENDER", job.to_string())
        .spawn()
        .unwrap()
}
fn wait_for(file: &Path) {
    let start = Instant::now();
    while !file.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{} never appeared",
            file.display()
        );
        sleep(ms(10));
    }
}

#[test]
fn a_holder_that_keeps_refreshing_is_never_taken_over() {
    let (_dir, file, _) = setup();
    let held = HeldLock::acquire(&file, options(1000, 600, 50)).unwrap();
    let error = HeldLock::acquire(&file, options(1500, 600, 50)).unwrap_err();
    assert!(matches!(error, LockError::Timeout { .. }), "{error}");
    held.assert_held().unwrap();
}

#[test]
fn a_holder_that_stopped_refreshing_loses_the_lock_and_its_write_is_refused() {
    let (_dir, file, lock) = setup();
    fs::write(&file, "{\"old\":1}\n").unwrap();
    let frozen = HeldLock::acquire(&file, options(1000, 600_000, 100_000)).unwrap();
    age(&lock, ms(5_000));
    let taker = HeldLock::acquire(&file, options(2000, 1000, 100)).unwrap();
    let error = write_json(&file, &json!({ "new": 1 }), Privacy::Normal, || {
        frozen.assert_held()
    })
    .unwrap_err();
    assert!(
        matches!(error, StoreError::Lock(LockError::Lost { .. })),
        "{error}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"old\":1}\n");
    // The late owner leaves the new owner's lock alone, and no temporary copy.
    drop(frozen);
    taker.assert_held().unwrap();
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn a_dead_process_lock_is_taken_over_with_or_without_a_token() {
    for text in [
        format!("{{\"pid\":{}}}", dead_pid()),
        format!("{{\"pid\":{},\"token\":\"x\"}}", dead_pid()),
    ] {
        let (_dir, file, lock) = setup();
        fs::write(&lock, text).unwrap();
        HeldLock::acquire(&file, options(2000, 60_000, 1000)).unwrap();
        assert!(!lock.exists());
    }
}

#[test]
fn an_empty_lock_is_being_written_not_dead() {
    let (_dir, file, lock) = setup();
    fs::write(&lock, "").unwrap();
    let error = HeldLock::acquire(&file, options(200, 60_000, 1000)).unwrap_err();
    assert!(error.to_string().contains("đang giữ khoá"), "{error}");
    assert!(lock.exists());
}

#[test]
fn the_lock_is_checked_before_the_rename_and_a_failed_write_leaves_no_copy() {
    let (dir, file, _) = setup();
    fs::create_dir(&file).unwrap(); // a rename onto a folder fails
    fs::write(file.join("x"), "").unwrap();
    let checks = Cell::new(0);
    let result = write_json(&file, &json!({ "key": "secret" }), Privacy::Secret, || {
        checks.set(checks.get() + 1);
        Ok(())
    });
    assert!(result.is_err());
    assert!(checks.get() >= 1);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// Not proof that another process took it: a virus scanner can hold a file for a moment.
#[test]
#[cfg(unix)]
fn a_lock_that_cannot_be_read_is_not_lost() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, file, lock) = setup();
    let held = HeldLock::acquire(&file, LockOptions::default()).unwrap();
    let mode = |mode| fs::set_permissions(&lock, fs::Permissions::from_mode(mode)).unwrap();
    mode(0);
    // root reads everything.
    if fs::read(&lock).is_err() {
        let error = held.assert_held().unwrap_err();
        assert!(matches!(error, LockError::Unknown { .. }), "{error}");
        let back = lock.clone();
        let opens = std::thread::spawn(move || {
            sleep(ms(30));
            fs::set_permissions(&back, fs::Permissions::from_mode(0o600)).unwrap();
        });
        held.assert_held().unwrap();
        opens.join().unwrap();
    }
    mode(0o600);
    drop(held);
    assert!(!lock.exists());
}

#[test]
fn a_short_stale_time_shortens_the_refresh() {
    let (_dir, file, lock) = setup();
    let held = HeldLock::acquire(&file, options(1000, 600, 60_000)).unwrap();
    let first = fs::metadata(&lock).unwrap().modified().unwrap();
    sleep(ms(400));
    assert!(fs::metadata(&lock).unwrap().modified().unwrap() > first);
    held.assert_held().unwrap();
}

#[test]
fn three_processes_are_never_inside_at_once() {
    let (_dir, file, _) = setup();
    // The first holds well past the 400 ms stale time while refreshing.
    let mut first = spawn_contender(&file, json!({ "hold": 1200 }));
    wait_for(&file.with_extension("inside"));
    let mut others = [json!({ "hold": 50 }), json!({ "hold": 50 })].map(|job| spawn_contender(&file, job));
    assert!(first.wait().unwrap().success());
    for other in &mut others {
        assert!(other.wait().unwrap().success());
    }
    assert_eq!(fs::read_to_string(file.with_extension("log")).unwrap(), "xxx");
}

#[test]
fn a_killed_holder_is_taken_over_within_the_wait() {
    let (_dir, file, lock) = setup();
    let mut holder = spawn_contender(&file, json!({ "die": true }));
    wait_for(&file.with_extension("inside"));
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(lock.exists());
    let start = Instant::now();
    HeldLock::acquire(&file, options(5000, 60_000, 1000)).unwrap();
    assert!(start.elapsed() < ms(2000));
}

#[cfg(unix)]
#[test]
fn off_windows_a_permission_error_is_real_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, file, _) = setup();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let start = Instant::now();
    let result = HeldLock::acquire(&file, options(5000, 60_000, 1000));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    // Root ignores folder permissions.
    if let Err(error) = result {
        assert!(matches!(error, LockError::Io(_)), "{error}");
        assert!(start.elapsed() < ms(1000));
    }
}
