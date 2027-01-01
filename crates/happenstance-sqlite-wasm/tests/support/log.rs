//! The event store's fixture, on both targets.
//!
//! One fixture is one file, and each `connect` is one more SQLite connection
//! onto it. The adapter's code is the same on both targets and cannot tell which
//! kind of file it has.

use happenstance_core::SequencePosition;
use happenstance_sqlite_wasm::BrowserEventStore;
use happenstance_testkit::{Capability, Fixture, Removed};
use rusqlite::{Connection, TransactionBehavior};

use super::file::TestFile;

#[derive(Debug)]
pub(crate) struct BrowserFixture {
    file: TestFile,
}

impl BrowserFixture {
    pub(crate) fn new() -> Self {
        Self {
            file: TestFile::new(),
        }
    }

    /// A connection of the test's own, beside the store's.
    pub(crate) fn raw(&self) -> Connection {
        let connection = self.file.connect();
        connection
            .pragma_update(None, "foreign_keys", true)
            .expect("the connection enforces foreign keys, as the store's does");
        connection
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
        BrowserEventStore::new(self.file.connect()).expect("the store opens on it")
    }

    /// Nothing to close. The rules drop their handles before they call this, a
    /// store holds the only connection it has, and this fixture keeps none.
    async fn reopen(&self) {}

    /// `AFTER` and not `BEFORE`: an ingest's insert that finds the event already
    /// there writes nothing, and only the second kind of trigger counts it.
    async fn arm_mid_batch_fault(&self, after: usize) {
        self.raw()
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS fault (remaining INTEGER NOT NULL);
                 DELETE FROM fault;
                 INSERT INTO fault (remaining) VALUES ({after});
                 CREATE TRIGGER IF NOT EXISTS fault_fires AFTER INSERT ON event BEGIN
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
