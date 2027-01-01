//! The projection store's fixture, on both targets. One fixture is one file.

use happenstance_core::ProjectionId;
use happenstance_sqlite_wasm::BrowserProjectionStore;
use happenstance_testkit::{Capability, ProjectionFixture, Reopened};

use super::file::TestFile;

#[derive(Debug)]
pub(crate) struct ReadModelsFixture {
    pub(crate) file: TestFile,
}

impl ReadModelsFixture {
    pub(crate) fn new() -> Self {
        Self {
            file: TestFile::new(),
        }
    }
}

impl ProjectionFixture for ReadModelsFixture {
    type Store = BrowserProjectionStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    const RESET_REFUSAL: Capability = Capability::SUPPORTED;

    /// A trigger that refuses the checkpoint, which is written after the rows.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    #[cfg(not(target_arch = "wasm32"))]
    const REOPEN: Capability = Capability::SUPPORTED;

    #[cfg(target_arch = "wasm32")]
    const REOPEN: Capability = Capability::declined(
        "this run keeps its files in SQLite's in-memory storage, which has nothing \
         to reopen. The same rules run over a real file on the host, in \
         tests/projections.rs",
    );

    async fn connect(&self) -> Self::Store {
        BrowserProjectionStore::new(self.file.connect()).expect("the store opens on it")
    }

    /// The rules drop their handles before they call this, and a store holds the
    /// only connection it has. So every connection is closed by now.
    async fn reopen(&self) -> Reopened {
        Reopened::Discarded
    }

    async fn arm_commit_fault(&self) {
        self.file
            .connect()
            .execute_batch(
                "CREATE TRIGGER fault_on_insert BEFORE INSERT ON projection_checkpoint
                 BEGIN SELECT RAISE(ABORT, 'a fault the fixture armed'); END;
                 CREATE TRIGGER fault_on_update BEFORE UPDATE ON projection_checkpoint
                 BEGIN SELECT RAISE(ABORT, 'a fault the fixture armed'); END;",
            )
            .expect("the triggers are created");
    }

    /// Through a handle of its own, so the protection has to be in the file.
    async fn protect_from_reset(&self, id: &ProjectionId) {
        self.connect()
            .await
            .protect_from_reset(id)
            .expect("the projection is protected");
    }
}
