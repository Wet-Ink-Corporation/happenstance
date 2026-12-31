//! Stores and helpers the backup tests share.

use core::num::NonZeroUsize;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use happenstance_core::{
    AppendCondition, Event, EventId, MemoryStoreError, Query, QueryItem, RecordedAt,
    SequencePosition, StoreId, StoreLimit, Tags,
};
use happenstance_sync::backup::{
    BackupCheck, BackupEnd, BackupFile, Chain, Export, Exported, FileError, Restore, Restored,
};
use happenstance_sync::write_group::{GroupOrderError, GroupPageBuilder};
use happenstance_sync::{
    GroupPage, IngestError, IngestGroup, IngestStore, Ingested, MemoryIngestStore, ReplicatedEvent,
    SendIngestStore, SendWriteGroupStore, Waiting, Watermark, WriteGroup, WriteGroupStore,
};

pub(crate) fn at(position: u64) -> SequencePosition {
    SequencePosition::new(position).expect("test positions are not 0")
}

pub(crate) fn store(byte: u8) -> StoreId {
    StoreId::from_bytes([byte; 16])
}

pub(crate) fn event(kind: &str, data: &'static [u8]) -> Event {
    Event::new(kind, data).expect("a valid event type")
}

pub(crate) fn minted(origin: u8, position: u64, millis: i64, event: Event) -> ReplicatedEvent {
    ReplicatedEvent::new(
        EventId::new(store(origin), at(position)),
        RecordedAt::from_millis(millis),
        event,
    )
}

/// A condition of two clauses that between them use every part a guard has.
pub(crate) fn guard() -> AppendCondition {
    let course = Tags::from_pairs([("course", "c1"), ("term", "2027")]).expect("valid tags");
    let items = [
        QueryItem::new(["Opened", "Closed"], course.clone()).expect("a valid item"),
        QueryItem::tagged(course).expect("a valid item"),
    ];
    AppendCondition::new(Query::from_items(items).expect("a valid query"))
        .and_guard(Query::all(), None)
}

/// A log that is exactly the groups it was given, under an identity a test can
/// change. It takes nothing in.
#[derive(Debug)]
pub(crate) struct FixedLog {
    pub(crate) id: Mutex<StoreId>,
    pub(crate) groups: Vec<WriteGroup>,
}

impl FixedLog {
    pub(crate) fn new(id: StoreId, groups: Vec<WriteGroup>) -> Self {
        Self {
            id: Mutex::new(id),
            groups,
        }
    }
}

impl SendWriteGroupStore for FixedLog {
    type Error = GroupOrderError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        let mut page = GroupPageBuilder::new(max_events);
        for group in &self.groups {
            if after.is_some_and(|after| group.first() <= after) {
                continue;
            }
            for event in group.events() {
                let offered = page.offer(group.first(), group.guard().cloned(), event.clone());
                if offered.is_break() {
                    return page.finish(Waiting::Unknown);
                }
            }
        }
        page.finish(Waiting::Nothing)
    }
}

impl SendIngestStore for FixedLog {
    type Error = MemoryStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        Ok(*self.id.lock().expect("no test panics holding it"))
    }

    async fn ingest(
        &self,
        _groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        panic!("nothing restores into a fixed log")
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        panic!("a backup asks for no watermark")
    }
}

/// A store that takes `calls` ingests and then refuses every other.
#[derive(Debug)]
pub(crate) struct FailsAfter {
    pub(crate) inner: MemoryIngestStore,
    pub(crate) calls: AtomicUsize,
}

impl SendWriteGroupStore for FailsAfter {
    type Error = GroupOrderError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        SendWriteGroupStore::read_groups(&self.inner, after, max_events).await
    }
}

impl SendIngestStore for FailsAfter {
    type Error = MemoryStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&self.inner).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        let left = self
            .calls
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |calls| {
                calls.checked_sub(1)
            });
        if left.is_err() {
            return Err(IngestError::exceeds_store_limit(
                StoreLimit::EventsPerBatch,
                groups.len(),
            ));
        }
        SendIngestStore::ingest(&self.inner, groups).await
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&self.inner).await
    }
}

/// Runs an export to its end.
pub(crate) async fn drain<S: WriteGroupStore + IngestStore>(
    mut export: Export<'_, S>,
) -> (Vec<u8>, BackupFile) {
    let mut bytes = Vec::new();
    loop {
        match export.next().await.expect("the store does not fail") {
            Exported::Chunk(chunk) => bytes.extend(chunk),
            Exported::Done(file) => return (bytes, file),
        }
    }
}

pub(crate) async fn full<S: WriteGroupStore + IngestStore>(store: &S) -> (Vec<u8>, BackupFile) {
    drain(
        Export::full(store)
            .await
            .expect("the store has an identity"),
    )
    .await
}

pub(crate) async fn since<S: WriteGroupStore + IngestStore>(
    store: &S,
    end: BackupEnd,
) -> (Vec<u8>, BackupFile) {
    drain(
        Export::following(store, end)
            .await
            .expect("the store is the same one"),
    )
    .await
}

/// Checks `bytes`, fed `chunk` bytes at a time.
pub(crate) fn check_in(bytes: &[u8], chunk: usize) -> Result<BackupFile, FileError> {
    let mut check = BackupCheck::new();
    for part in bytes.chunks(chunk) {
        check.feed(part)?;
    }
    check.finish()
}

pub(crate) fn check(bytes: &[u8]) -> Result<BackupFile, FileError> {
    check_in(bytes, usize::MAX)
}

/// The chain `files` make, each checked first.
pub(crate) fn chain(files: &[&[u8]]) -> Chain {
    let checked: Vec<BackupFile> = files
        .iter()
        .map(|bytes| check(bytes).expect("a whole file"))
        .collect();
    Chain::new(checked).expect("each file follows the one before it")
}

/// Restores `files` into `target`, every file whole.
pub(crate) async fn restore_into<S: WriteGroupStore + IngestStore>(
    target: &S,
    files: &[&[u8]],
) -> Restored {
    let mut restore = Restore::new(target, chain(files));
    for file in files {
        assert!(restore.feed(file).await.is_ok(), "the file is taken");
    }
    match restore.finish().await {
        Ok(restored) => restored,
        Err(error) => panic!("the restore finishes: {error}"),
    }
}

/// Every write group a store holds, without the positions it gave them.
pub(crate) async fn log_of<S: WriteGroupStore>(
    store: &S,
) -> Vec<(Option<AppendCondition>, Vec<ReplicatedEvent>)> {
    let everything = NonZeroUsize::new(10_000).expect("not 0");
    let page = store.read_groups(None, everything).await;
    page.expect("the store reads")
        .groups
        .into_iter()
        .map(|group| (group.guard().cloned(), group.events().to_vec()))
        .collect()
}
