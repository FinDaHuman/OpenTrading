//! A lock on a file shared by every OpenTrading process, 0.7.0 included: `<file>.lock`, created
//! exclusively, holding the owner's pid and a token unique to this hold.
//!
//! The owner touches the lock every `refresh` while it holds it. A lock is taken over when its pid is
//! gone, or when nobody touched it for `stale` (a reused pid, a machine that slept). Waiting longer than
//! `timeout` is an error, never a silent overwrite. An owner that froze can still lose the lock while it
//! runs: [`HeldLock::assert_held`] lets it check right before it commits.
//!
//! On Windows a lock its owner is deleting stays in the folder for a moment, and creating it then fails
//! with a permission error instead of "exists". A real permission problem gives the same code, so there
//! both wait, and only one that outlasts `timeout` is reported.

use rand::RngExt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy)]
pub struct LockOptions {
    pub timeout: Duration,
    pub stale: Duration,
    pub refresh: Duration,
}

impl Default for LockOptions {
    fn default() -> Self {
        // Stale after six refreshes: a live owner is never this late.
        Self {
            timeout: Duration::from_secs(10),
            stale: Duration::from_secs(30),
            refresh: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(
        "Không ghi được {file}: một tiến trình OpenTrading khác đang giữ khoá {lock} quá {seconds}s. Thử lại sau; nếu không còn OpenTrading nào chạy thì xoá file khoá đó."
    )]
    Timeout {
        file: String,
        lock: String,
        seconds: u64,
    },
    #[error("Không ghi được {file}: không đọc được khoá {lock} để kiểm, thay đổi chưa được lưu. Thử lại.")]
    Unknown { file: String, lock: String },
    #[error(
        "Không ghi được {file}: khoá {lock} đã bị tiến trình khác chiếm, thay đổi chưa được lưu. Thử lại."
    )]
    Lost { file: String, lock: String },
}

#[derive(PartialEq)]
enum State {
    Ours,
    Lost,
    /// Unreadable for another reason than being gone: no proof that another process took it.
    Unknown,
}

fn check(lock: &Path, token: &str) -> State {
    match fs::read_to_string(lock) {
        Ok(text) if text.contains(&format!("\"token\":\"{token}\"")) => State::Ours,
        Ok(_) => State::Lost,
        Err(e) if e.kind() == ErrorKind::NotFound => State::Lost,
        Err(_) => State::Unknown,
    }
}

fn check_settled(lock: &Path, token: &str) -> State {
    for attempt in 1..=3 {
        let state = check(lock, token);
        if state != State::Unknown {
            return state;
        }
        thread::sleep(Duration::from_millis(20 * attempt));
    }
    check(lock, token)
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only asks whether the process exists.
    let sent = unsafe { libc::kill(pid, 0) } == 0;
    // EPERM: it exists, it is just not ours to signal.
    sent || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
        }
        let mut code = 0;
        let known = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        !known || code == STILL_ACTIVE as u32
    }
}

/// The number after `"pid":`. Read by hand: a lock written before tokens existed still parses.
fn pid_of(text: &str) -> Option<u32> {
    let rest = &text[text.find("\"pid\":")? + 6..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok().filter(|pid| *pid != 0)
}

/// A stale lock's content and time, so the takeover can tell that nobody replaced or refreshed it since.
fn stale_lock(lock: &Path, stale: Duration) -> Option<(String, SystemTime)> {
    let text = fs::read_to_string(lock).ok()?;
    let modified = fs::metadata(lock).ok()?.modified().ok()?;
    if modified.elapsed().is_ok_and(|age| age > stale) {
        return Some((text, modified));
    }
    // An empty file is a lock being written right now, not a dead one.
    let pid = pid_of(&text)?;
    (pid != std::process::id() && !alive(pid)).then_some((text, modified))
}

fn contended(error: &io::Error) -> bool {
    error.kind() == ErrorKind::AlreadyExists
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32)))
}

/// A lock this process holds. Dropping it releases it.
#[derive(Debug)]
pub struct HeldLock {
    file: PathBuf,
    lock: PathBuf,
    token: String,
    refresher: Option<(Sender<()>, JoinHandle<()>)>,
}

impl HeldLock {
    pub fn acquire(file: &Path, options: LockOptions) -> Result<Self, LockError> {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        let lock = PathBuf::from(name);
        let token = uuid::Uuid::new_v4().to_string();
        let deadline = Instant::now() + options.timeout;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        loop {
            // A refusal other than "it exists", or a takeover that failed: reported if the wait runs out on it.
            let mut refused = None;
            match OpenOptions::new().write(true).create_new(true).open(&lock) {
                Ok(mut handle) => {
                    let at = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    let text = format!(
                        "{{\"pid\":{},\"at\":{at},\"token\":\"{token}\"}}",
                        std::process::id()
                    );
                    if let Err(error) = handle.write_all(text.as_bytes()) {
                        // An empty lock reads as "being written" to everyone else: remove it.
                        drop(handle);
                        let _ = fs::remove_file(&lock);
                        return Err(error.into());
                    }
                    break;
                }
                Err(error) if !contended(&error) => return Err(error.into()),
                Err(error) if error.kind() != ErrorKind::AlreadyExists => refused = Some(error),
                Err(_) => {
                    if let Some((text, modified)) = stale_lock(&lock, options.stale) {
                        // Only the dead owner's lock goes, not one just created or just refreshed.
                        let same = fs::read_to_string(&lock).is_ok_and(|now| now == text)
                            && fs::metadata(&lock)
                                .and_then(|m| m.modified())
                                .is_ok_and(|now| now == modified);
                        if same {
                            match fs::remove_file(&lock) {
                                Ok(()) => continue,
                                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                                Err(e) => refused = Some(e),
                            }
                        }
                    }
                }
            }
            if Instant::now() > deadline {
                return Err(match refused {
                    Some(error) => error.into(),
                    None => LockError::Timeout {
                        file: file.display().to_string(),
                        lock: lock.display().to_string(),
                        seconds: options.timeout.as_secs_f64().round() as u64,
                    },
                });
            }
            thread::sleep(Duration::from_millis(rand::rng().random_range(10..50)));
        }
        let refresher = Some(refresh(
            lock.clone(),
            token.clone(),
            options.refresh.min(options.stale / 6),
        ));
        Ok(Self {
            file: file.to_owned(),
            lock,
            token,
            refresher,
        })
    }

    /// Fails when another process took the lock over since it was acquired.
    pub fn assert_held(&self) -> Result<(), LockError> {
        let (file, lock) = (self.file.display().to_string(), self.lock.display().to_string());
        match check_settled(&self.lock, &self.token) {
            State::Ours => Ok(()),
            State::Unknown => Err(LockError::Unknown { file, lock }),
            State::Lost => Err(LockError::Lost { file, lock }),
        }
    }
}

fn refresh(lock: PathBuf, token: String, every: Duration) -> (Sender<()>, JoinHandle<()>) {
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = thread::spawn(move || {
        while stopped.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
            match check(&lock, &token) {
                State::Lost => return,
                State::Ours => {
                    let _ = File::options()
                        .write(true)
                        .open(&lock)
                        .and_then(|f| f.set_modified(SystemTime::now()));
                }
                State::Unknown => {}
            }
        }
    });
    (stop, thread)
}

impl Drop for HeldLock {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.refresher.take() {
            drop(stop);
            let _ = thread.join();
        }
        // Another process's lock (it took ours over) is left alone.
        if check_settled(&self.lock, &self.token) == State::Ours {
            let _ = fs::remove_file(&self.lock);
        }
    }
}
