//! What draws the console of this process on Windows.

/// A terminal of its own, such as Windows Terminal, and not the old console window. A program opened by a double
/// click gets no `WT_SESSION`, although Windows Terminal draws it: only the console's window tells.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn is_drawn_by_terminal() -> bool {
    use windows_sys::Win32::System::Console::GetConsoleWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut name = [0u16; 64];
    // SAFETY: no arguments; the second call gets the length of the buffer it writes to.
    let length = unsafe {
        let window = GetConsoleWindow();
        if window.is_null() {
            return false;
        }
        GetClassNameW(window, name.as_mut_ptr(), name.len() as i32)
    };
    let length = usize::try_from(length).unwrap_or(0).min(name.len());
    String::from_utf16_lossy(&name[..length]) == "PseudoConsoleWindow"
}

#[cfg(not(windows))]
pub fn is_drawn_by_terminal() -> bool {
    false
}
