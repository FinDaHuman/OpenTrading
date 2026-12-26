//! Stopping programs we started.

use std::process::Command;

/// Stops a process and everything it started, first asking, then by force. On Unix the process must lead its
/// own group.
pub fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        let Ok(group) = i32::try_from(pid) else { return };
        // 0 and 1 would mean our own group and every process.
        if group <= 1 {
            return;
        }
        let signal = move |signal| {
            // SAFETY: a plain system call; a group that is gone is an error we ignore.
            unsafe { libc::kill(-group, signal) };
        };
        signal(libc::SIGTERM);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            signal(libc::SIGKILL);
        });
    }
    #[cfg(not(unix))]
    {
        use std::process::Stdio;
        let mut kill = Command::new("taskkill");
        let kill = kill
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = kill.spawn();
    }
}

/// Runs a program on its own and forgets it; whether it started.
pub fn launch(program: &str, args: &[&str]) -> bool {
    use std::process::Stdio;
    let mut command = Command::new(program);
    let command = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match command.spawn() {
        Ok(mut child) => {
            // Waited for, so that it does not stay behind as a zombie.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}
