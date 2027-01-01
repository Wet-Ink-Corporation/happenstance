//! The sync suites' fixture, on both targets: the event store's own, over the
//! same kind of file.

use happenstance_core::SequencePosition;
use happenstance_sqlite_wasm::BrowserEventStore;
use happenstance_sync_testkit::{IngestFixture, Violation};
use happenstance_testkit::{Capability, Fixture, Removed};

use super::log::BrowserFixture;

impl IngestFixture for BrowserFixture {
    type Store = BrowserEventStore;

    /// The event store suite's trigger. An ingest writes its rows as an append
    /// does.
    const MID_GROUP_FAULT: Capability = Capability::SUPPORTED;

    const REMOVAL: Capability = Capability::SUPPORTED;

    const MAX_EVENT_DATA_LEN: Option<usize> = Some(BrowserEventStore::MAX_EVENT_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> = Some(BrowserEventStore::MAX_TAGS_PER_EVENT);
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(BrowserEventStore::MAX_EVENTS_PER_BATCH);

    async fn connect(&self) -> Self::Store {
        Fixture::connect(self).await
    }

    async fn arm_mid_group_fault(&self, after: usize) -> Result<(), Violation> {
        Fixture::arm_mid_batch_fault(self, after).await;
        Ok(())
    }

    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        Fixture::remove_outside_port(self, positions).await
    }
}
