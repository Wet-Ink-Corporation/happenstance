//! `event_store`'s `# Blocking` remedies, held to an `append` that really waits.
//!
//! Each test holds the file's write lock on one connection and has an `append`
//! wait for it on another. The lock is released only by the task that is meant
//! to keep running, so a remedy that did not work would leave nobody to release
//! it, and the `append` would come back `Busy` when the timeout ran out. No
//! test measures time.

#![cfg(feature = "event-store")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use happenstance_core::{Event, SendEventStore as _};
use happenstance_sqlite::connection::open_configured;
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sqlite::rusqlite::Connection;
use tokio::runtime::Handle;

fn placed() -> Vec<Event> {
    vec![Event::new("OrderPlaced", "{}").expect("a valid event")]
}

/// A directory of one test's own, removed with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Self {
        let name = format!("happenstance-sqlite-blocking-{test}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir(&path).expect("no earlier run has this process id");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Drop cannot report, and a leftover temporary directory harms nothing.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A second connection onto `path`, holding the write lock.
fn hold_the_write_lock(path: &Path) -> Connection {
    let holder = open_configured(path).expect("the file opens twice");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("nobody else is writing yet");
    holder
}

/// One thread, and it stays free: the `append` waits on a blocking thread, and
/// a second handle on the same file answers while it does.
#[tokio::test(flavor = "current_thread")]
async fn a_blocking_thread_and_a_second_handle_keep_one_thread_free() {
    let dir = Scratch::new("blocking-thread");
    let path = dir.0.join("events.db");
    let writer = Arc::new(SqliteEventStore::open(&path).expect("the store opens"));
    let reader = SqliteEventStore::open(&path).expect("a second handle opens");
    let first = writer.append(&placed(), None).await.expect("no contention");
    let holder = hold_the_write_lock(&path);

    let runtime = Handle::current();
    let appending = Arc::clone(&writer);
    let waiting = tokio::task::spawn_blocking(move || {
        runtime.block_on(async { appending.append(&placed(), None).await })
    });

    assert_eq!(reader.head().await.expect("WAL readers"), Some(first));
    assert!(!waiting.is_finished(), "the append did not wait");
    holder.execute_batch("ROLLBACK").expect("the lock releases");
    let second = waiting
        .await
        .expect("the blocking thread finishes")
        .expect("the append gets the lock");
    assert!(second > first);
}

/// Two workers' worth of tasks and one worker thread: `block_in_place` hands
/// the other task to a new thread, and that task is what releases the lock.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn block_in_place_leaves_the_other_tasks_running() {
    let dir = Scratch::new("in-place");
    let path = dir.0.join("events.db");
    let store = SqliteEventStore::open(&path).expect("the store opens");
    let holder = hold_the_write_lock(&path);

    let appended = tokio::spawn(async move {
        // Queued behind this task on the only worker, so it can run during the
        // append only if the worker's queue is handed over.
        let release = tokio::spawn(async move { holder.execute_batch("ROLLBACK") });
        let appended = tokio::task::block_in_place(|| {
            Handle::current().block_on(async { store.append(&placed(), None).await })
        });
        release
            .await
            .expect("the task finishes")
            .expect("the lock releases");
        appended
    });

    appended
        .await
        .expect("the task finishes")
        .expect("the append gets the lock");
}
