//! One database file of a test's own.
//!
//! On the host it is a real one. On `wasm32` it is in SQLite's in-memory
//! storage, which finds a file by its name as a disk does, so a second
//! connection there is a second connection too.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

/// A file nothing else uses. On the host it is removed at the end.
#[derive(Debug)]
pub(crate) struct TestFile {
    path: PathBuf,
}

impl TestFile {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = path(ordinal);
        // One left by a run that was stopped would not be empty.
        #[cfg(not(target_arch = "wasm32"))]
        remove(&path);
        Self { path }
    }

    /// One more connection onto it.
    pub(crate) fn connect(&self) -> Connection {
        Connection::open(&self.path).expect("the test's file opens")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn path(ordinal: u64) -> PathBuf {
    // The binary's name too: two of them may run at once, and an identifier of
    // a process that ended may be given out again.
    let name = format!(
        "happenstance-sqlite-wasm-{}-{}-{ordinal}.db",
        env!("CARGO_CRATE_NAME"),
        std::process::id()
    );
    std::env::temp_dir().join(name)
}

#[cfg(target_arch = "wasm32")]
fn path(ordinal: u64) -> PathBuf {
    PathBuf::from(format!("happenstance-{ordinal}.db"))
}

/// Takes a file away, with the journal SQLite may have left beside it.
#[cfg(not(target_arch = "wasm32"))]
fn remove(path: &std::path::Path) {
    for path in [path.to_owned(), path.with_extension("db-journal")] {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                panic!("the test's file could not be removed: {error}")
            }
            _ => {}
        }
    }
}

/// In memory there is nothing to take away, and no name is used twice.
#[cfg(not(target_arch = "wasm32"))]
impl Drop for TestFile {
    fn drop(&mut self) {
        remove(&self.path);
    }
}
