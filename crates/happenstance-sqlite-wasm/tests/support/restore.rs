//! A log put back from a copy of its file, on both targets.

use std::cell::RefCell;

use happenstance_core::{Event, EventStore};
use happenstance_sqlite_wasm::BrowserEventStore;
use happenstance_sync::StoreSyncPeer;
use happenstance_sync_testkit::{RestoreFixture, Violation};

use super::file::TestFile;

const VT_6: &str = "VT-6";

/// What the fixture does once the copy is the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterRestore {
    /// What the crate's root says to do: give the log a new identity.
    Remint,
    /// Nothing. This is the control: the rule has to fail on it.
    #[cfg(not(target_arch = "wasm32"))]
    Nothing,
}

/// A log, and the last copy made of it. Each `RefCell` is borrowed for one
/// statement: the trait's methods take `&self`, and restoring changes files.
#[derive(Debug)]
pub(crate) struct CopiedLog {
    log: RefCell<TestFile>,
    copy: RefCell<Option<TestFile>>,
    after_restore: AfterRestore,
}

impl CopiedLog {
    pub(crate) fn new(after_restore: AfterRestore) -> Self {
        Self {
            log: RefCell::new(TestFile::new()),
            copy: RefCell::new(None),
            after_restore,
        }
    }

    fn open(&self) -> BrowserEventStore {
        BrowserEventStore::new(self.log.borrow().connect()).expect("the store opens on it")
    }
}

impl RestoreFixture for CopiedLog {
    type Peer = StoreSyncPeer<BrowserEventStore, BrowserEventStore>;

    async fn connect(&self) -> Self::Peer {
        StoreSyncPeer::new(self.open(), self.open())
    }

    async fn append_local(&self, events: &[Event]) -> Result<(), Violation> {
        EventStore::append(&self.open(), events, None)
            .await
            .map(drop)
            .map_err(|error| Violation::new(VT_6, format!("a local append was refused: {error}")))
    }

    /// `VACUUM INTO` and not a copy of the bytes, because SQLite's storage in
    /// memory has no file to copy. Either way the copy holds the same rows, the
    /// position counter and the identity.
    async fn back_up(&self) -> Result<(), Violation> {
        let copy = TestFile::new();
        self.log
            .borrow()
            .connect()
            .execute("VACUUM INTO ?1", [copy.connect().path()])
            .map_err(|error| Violation::new(VT_6, format!("the log was not copied: {error}")))?;
        self.copy.replace(Some(copy));
        Ok(())
    }

    async fn restore(&self) -> Result<(), Violation> {
        let copy = self
            .copy
            .take()
            .ok_or_else(|| Violation::new(VT_6, "the fixture restored before any backup"))?;
        self.log.replace(copy);
        match self.after_restore {
            AfterRestore::Remint => self.open().remint_identity().map(drop).map_err(|error| {
                Violation::new(VT_6, format!("the documented re-mint failed: {error}"))
            }),
            #[cfg(not(target_arch = "wasm32"))]
            AfterRestore::Nothing => Ok(()),
        }
    }
}
