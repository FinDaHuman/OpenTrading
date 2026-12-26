//! Reminders ride on the user message inside this tag; UIs hide it, history keeps it.

pub const REMINDER_TAG: &str = "nhac_nho";
/// What the agent loop appends when it cuts the recalled memory section to its cap.
pub const REMINDER_CAP_MARK: &str = "[… cut]";
/// The same mark before 20/11/2026, still in saved sessions.
pub const LEGACY_REMINDER_CAP_MARK: &str = "[… đã cắt bớt]";

pub fn remind(text: &str) -> String {
    format!("<{REMINDER_TAG}>\n{text}\n</{REMINDER_TAG}>")
}
