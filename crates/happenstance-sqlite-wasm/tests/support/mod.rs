//! The fixture both conformance targets share.
//!
//! One fixture is one file, and each `connect` is one more SQLite connection
//! onto it. On the host the file is a real one. On `wasm32` it is in SQLite's
//! in-memory storage, which finds a file by its name as a disk does, so a second
//! connection there is a second connection too.
//!
//! The adapter's code is the same on both and cannot tell which it has.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use happenstance_core::SequencePosition;
use happenstance_sqlite_wasm::BrowserEventStore;
use happenstance_testkit::{Capability, Fixture, Removed};
use rusqlite::{Connection, TransactionBehavior};

#[derive(Debug)]
pub(crate) struct BrowserFixture {
    path: PathBuf,
}

impl BrowserFixture {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = file(ordinal);
        // One left by a run that was stopped would not be empty.
        #[cfg(not(target_arch = "wasm32"))]
        remove_file(&path);
        Self { path }
    }

    /// A connection of the test's own, beside the store's.
    pub(crate) fn raw(&self) -> Connection {
        let connection = Connection::open(&self.path).expect("the fixture's file opens");
        connection
            .pragma_update(None, "foreign_keys", true)
            .expect("the connection enforces foreign keys, as the store's does");
        connection
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file(ordinal: u64) -> PathBuf {
    let name = format!(
        "happenstance-sqlite-wasm-{}-{ordinal}.db",
        std::process::id()
    );
    std::env::temp_dir().join(name)
}

#[cfg(target_arch = "wasm32")]
fn file(ordinal: u64) -> PathBuf {
    PathBuf::from(format!("happenstance-{ordinal}.db"))
}

/// Takes a file away, with the journal SQLite may have left beside it.
#[cfg(not(target_arch = "wasm32"))]
fn remove_file(path: &std::path::Path) {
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
impl Drop for BrowserFixture {
    fn drop(&mut self) {
        remove_file(&self.path);
    }
}

impl Fixture for BrowserFixture {
    type Store = BrowserEventStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    #[cfg(not(target_arch = "wasm32"))]
    const REOPEN: Capability = Capability::SUPPORTED;

    #[cfg(target_arch = "wasm32")]
    const REOPEN: Capability = Capability::declined(
        "this run keeps its files in SQLite's in-memory storage, which has nothing \
         to reopen. The storage that lasts is the browser's origin-private file \
         system, and Node does not have it. The same rules run over a real file on \
         the host, in tests/conformance.rs",
    );

    /// A trigger that refuses a row, as `happenstance-cloudflare`'s fixture has.
    const MID_BATCH_FAULT: Capability = Capability::SUPPORTED;

    /// Tags that are not text, in the last row there is. The store reads a page
    /// at a time, so it finds them after it has read good rows.
    const READ_FAULT: Capability = Capability::SUPPORTED;

    const REMOVAL: Capability = Capability::SUPPORTED;

    const MAX_EVENT_DATA_LEN: Option<usize> = Some(BrowserEventStore::MAX_EVENT_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> = Some(BrowserEventStore::MAX_TAGS_PER_EVENT);
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(BrowserEventStore::MAX_EVENTS_PER_BATCH);

    async fn connect(&self) -> Self::Store {
        let connection = Connection::open(&self.path).expect("the fixture's file opens");
        BrowserEventStore::new(connection).expect("the store opens on it")
    }

    /// Nothing to close. The rules drop their handles before they call this, a
    /// store holds the only connection it has, and this fixture keeps none.
    async fn reopen(&self) {}

    async fn arm_mid_batch_fault(&self, after: usize) {
        self.raw()
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS fault (remaining INTEGER NOT NULL);
                 DELETE FROM fault;
                 INSERT INTO fault (remaining) VALUES ({after});
                 CREATE TRIGGER IF NOT EXISTS fault_fires BEFORE INSERT ON event BEGIN
                     UPDATE fault SET remaining = remaining - 1;
                     SELECT RAISE(ABORT, 'a fault the fixture armed')
                     FROM fault WHERE remaining < 0;
                 END;"
            ))
            .expect("the trigger is created");
    }

    async fn arm_read_fault(&self) {
        let changed = self
            .raw()
            .execute(
                "UPDATE event SET tags = X'FF' WHERE position = (SELECT max(position) FROM event)",
                [],
            )
            .expect("the last row is changed");
        assert_eq!(changed, 1, "there is no row to break");
    }

    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        let mut distinct: Vec<i64> = positions
            .iter()
            .map(|position| i64::try_from(position.get()).expect("a SQLite position fits"))
            .collect();
        distinct.sort_unstable();
        distinct.dedup();

        let mut connection = self.raw();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("the removal takes the write lock");
        for position in distinct {
            transaction
                .execute(
                    "UPDATE tag_cardinality SET events = events - 1 \
                     WHERE tag IN (SELECT tag FROM event_tag WHERE position = ?1)",
                    [position],
                )
                .expect("the tag counts go down");
            transaction
                .execute("DELETE FROM event_tag WHERE position = ?1", [position])
                .expect("the tag rows go");
            let removed = transaction
                .execute("DELETE FROM event WHERE position = ?1", [position])
                .expect("the event goes");
            assert_eq!(removed, 1, "nothing is stored at position {position}");
        }
        transaction.commit().expect("the removal commits");
        Removed::Deleted
    }
}
