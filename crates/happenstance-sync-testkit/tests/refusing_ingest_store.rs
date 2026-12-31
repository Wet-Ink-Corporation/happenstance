//! A conformant store that refuses a second writer rather than making it wait.
//!
//! ES-43 lets a store answer `Busy` where another would block, and a rule that
//! races two writes must not turn it red for that. This is the store: it takes
//! its write lock without waiting, awaits while holding it, and refuses whoever
//! arrives meanwhile. It is the shape of `SQLITE_BUSY` with no timeout, behind
//! an async hop.
//!
//! It runs the whole ingest family, and the one rule that races is
//! `a_guard_holds_against_a_concurrent_ingest` (#588).

#![cfg(not(target_arch = "wasm32"))]

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use happenstance_core::futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventId, Query, ReadOptions, SendEventStore,
    SequencePosition, SequencedEvent, StoreId, StoreLimit,
};
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, Ingested, SendIngestStore, Watermark,
};
use happenstance_sync_testkit::{IngestFixture, MemoryIngestFixture, MemoryIngestHandle};
use happenstance_testkit::{Capability, Removed};

/// The one way this store fails: another writer held the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Locked;

impl core::fmt::Display for Locked {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("another writer holds the lock")
    }
}

impl core::error::Error for Locked {}

impl Classify for Locked {
    fn class(&self) -> FailureClass {
        FailureClass::Transient
    }
}

/// The write lock: held, or not.
///
/// A flag behind a mutex, and not the mutex itself, whose guard could not be
/// held across an `await`. The mutex is held only to read or change the flag.
#[derive(Debug, Default)]
struct WriteLock(Mutex<bool>);

impl WriteLock {
    /// Takes the lock, or refuses at once.
    fn take(&self) -> Result<Holding<'_>, Locked> {
        if core::mem::replace(&mut *self.held(), true) {
            Err(Locked)
        } else {
            Ok(Holding(self))
        }
    }

    /// The flag. No panic can leave it half changed, so poison says nothing.
    fn held(&self) -> MutexGuard<'_, bool> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The lock while it is held. Released on drop, so a cancelled write lets go.
struct Holding<'a>(&'a WriteLock);

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        *self.0.held() = false;
    }
}

/// One store: the oracle, behind the lock every handle shares.
#[derive(Debug, Clone, Default)]
struct RefusingFixture {
    oracle: MemoryIngestFixture,
    lock: Arc<WriteLock>,
}

#[derive(Debug, Clone)]
struct RefusingHandle {
    oracle: MemoryIngestHandle,
    lock: Arc<WriteLock>,
}

impl IngestFixture for RefusingFixture {
    type Store = RefusingHandle;

    const MID_GROUP_FAULT: Capability = Capability::declined(
        "this store writes through the in-memory oracle, which extends its log once for a \
         whole call, so no fault can land between two rows of a group",
    );

    const REMOVAL: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        RefusingHandle {
            oracle: self.oracle.connect().await,
            lock: Arc::clone(&self.lock),
        }
    }

    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        self.oracle.remove_outside_port(positions).await
    }
}

impl SendEventStore for RefusingHandle {
    type Error = Locked;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        Reading(Box::pin(SendEventStore::read(&self.oracle, query, options)))
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        let _holding = self.lock.take().map_err(AppendError::Busy)?;
        tokio::task::yield_now().await;
        SendEventStore::append(&self.oracle, events, condition)
            .await
            .map_err(|error| error.map_store(|never| match never {}))
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        SendEventStore::head(&self.oracle)
            .await
            .map_err(|never| match never {})
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        SendEventStore::contains_event_id(&self.oracle, id)
            .await
            .map_err(|never| match never {})
    }
}

/// The oracle's read, under this store's error type.
struct Reading<S>(std::pin::Pin<Box<S>>);

impl<S> Stream for Reading<S>
where
    S: Stream<Item = Result<SequencedEvent, happenstance_core::MemoryStoreError>>,
{
    type Item = Result<SequencedEvent, Locked>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0
            .as_mut()
            .poll_next(cx)
            .map(|item| item.map(|read| read.map_err(|never| match never {})))
    }
}

impl SendIngestStore for RefusingHandle {
    type Error = Locked;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&self.oracle)
            .await
            .map_err(|never| match never {})
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        let _holding = self.lock.take().map_err(IngestError::Busy)?;
        tokio::task::yield_now().await;
        SendIngestStore::ingest(&self.oracle, groups)
            .await
            .map_err(|error| match error {
                IngestError::UnheldOwnIdentity { id, .. } => IngestError::unheld_own_identity(id),
                IngestError::ExceedsStoreLimit { limit, len, .. } => {
                    IngestError::exceeds_store_limit(limit, len)
                }
                IngestError::Busy(never) | IngestError::Store(never) => match never {},
                // `#[non_exhaustive]`: an arm the oracle gains later. Nothing
                // here can translate it, and a limit no rule declares is a
                // refusal the family reports.
                _ => IngestError::exceeds_store_limit(StoreLimit::EventsPerBatch, 0),
            })
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&self.oracle)
            .await
            .map_err(|never| match never {})
    }
}

happenstance_sync_testkit::ingest_store_conformance!(crate::RefusingFixture::default());
