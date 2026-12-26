//! The tools that read, find and change the user's files.

mod read;
mod search;
mod write;

pub use read::{ReadOptions, read_file, read_path};
pub use search::{glob_files, grep_files};
pub use write::{WriteDeps, edit_file, write_file};

/// Runs disk work off the async threads. A worker that panics is one failed call.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|_| Err("The file could not be processed.".into()))
}
