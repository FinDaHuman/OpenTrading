//! The one deadline and retry policy of the turn binding's two reads (INVESTOR.md and the constraint store),
//! and the words a disk error is shown with. A read that fails is never turned into "nothing there": the
//! caller gets the error and holds the turn.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

pub const DEADLINE: Duration = Duration::from_millis(2000);
/// Windows antivirus and sync tools hold a file for a moment: retry in under a second in all.
const RETRY_WINDOW: Duration = Duration::from_millis(900);
const RETRY_DELAYS_MS: [u64; 3] = [100, 200, 300];

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub deadline: Duration,
    pub retry_window: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            deadline: DEADLINE,
            retry_window: RETRY_WINDOW,
        }
    }
}

/// Short Vietnamese reason of a disk error; never the file's content.
pub fn disk_reason(error: &io::Error, file: &Path) -> String {
    // Windows answers "access denied" when a folder is opened as a file.
    if error.kind() == io::ErrorKind::PermissionDenied && file.is_dir() {
        return "đường dẫn là thư mục, không phải file".into();
    }
    use io::ErrorKind::{IsADirectory, PermissionDenied, ResourceBusy, TimedOut, WouldBlock};
    match error.kind() {
        PermissionDenied => "không có quyền đọc file".into(),
        ResourceBusy | WouldBlock => "file đang bị chương trình khác giữ".into(),
        IsADirectory => "đường dẫn là thư mục, không phải file".into(),
        TimedOut => "ổ đĩa không phản hồi".into(),
        _ if is_held(error) => "file đang bị chương trình khác giữ".into(),
        _ => format!(
            "lỗi {}",
            error.raw_os_error().map_or("không rõ".into(), |c| c.to_string())
        ),
    }
}

/// ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION on Windows.
fn is_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

pub fn timeout_reason(deadline: Duration) -> String {
    let ms = deadline.as_millis();
    let text = if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{} giây", ms as f64 / 1000.0)
    };
    format!("đọc quá {text} (ổ đĩa chưa sẵn sàng?)")
}

/// Disk errors worth a retry; a reader adds its own (a busy store).
pub fn is_passing(error: &io::Error) -> bool {
    use io::ErrorKind::{PermissionDenied, ResourceBusy, WouldBlock};
    matches!(error.kind(), ResourceBusy | PermissionDenied | WouldBlock) || is_held(error)
}

/// Runs the blocking `once`, again 100, 200, 300 ms apart while `passing` says the error is passing and the
/// first failure is younger than the window, all under one deadline. `None`: the deadline passed (a drive
/// that is not ready, a network share that hangs).
pub async fn timed_read<T: Send + 'static, E: Send + 'static>(
    once: impl Fn() -> Result<T, E> + Send + 'static,
    passing: impl Fn(&E) -> bool + Send + 'static,
    limits: Limits,
) -> Option<Result<T, E>> {
    let read = tokio::task::spawn_blocking(move || {
        let mut failed_at = None;
        let mut delays = RETRY_DELAYS_MS.into_iter().map(Duration::from_millis);
        loop {
            let error = match once() {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let first: &mut Instant = failed_at.get_or_insert_with(Instant::now);
            match delays.next() {
                Some(delay) if passing(&error) && first.elapsed() + delay <= limits.retry_window => {
                    std::thread::sleep(delay);
                }
                _ => return Err(error),
            }
        }
    });
    tokio::time::timeout(limits.deadline, read).await.ok()?.ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test]
    async fn retries_what_passes_and_gives_up_on_time() {
        let run = |fail: u32, passing: bool| async move {
            let calls = Arc::new(AtomicU32::new(0));
            let count = calls.clone();
            let once = move || {
                if count.fetch_add(1, Ordering::SeqCst) < fail {
                    Err("e")
                } else {
                    Ok(1)
                }
            };
            let result = timed_read(once, move |_| passing, Limits::default()).await;
            (result, calls.load(Ordering::SeqCst))
        };
        assert_eq!(run(2, true).await, (Some(Ok(1)), 3));
        assert_eq!(run(9, true).await, (Some(Err("e")), 4));
        assert_eq!(run(9, false).await, (Some(Err("e")), 1));
        let hangs = || -> Result<(), ()> {
            std::thread::sleep(Duration::from_millis(300));
            Ok(())
        };
        let limits = Limits {
            deadline: Duration::from_millis(30),
            ..Limits::default()
        };
        assert_eq!(timed_read(hangs, |_| true, limits).await, None);
        assert_eq!(timeout_reason(DEADLINE), "đọc quá 2 giây (ổ đĩa chưa sẵn sàng?)");
    }
}
