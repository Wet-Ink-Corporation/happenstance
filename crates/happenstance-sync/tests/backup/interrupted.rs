//! A store that fails, and a caller that gives up, at every await in turn.

use core::num::NonZeroUsize;
use core::pin::pin;
use core::sync::atomic::{AtomicUsize, Ordering};
use core::task::{Context, Poll, Waker};

use happenstance_core::{EventStore, SequencePosition, StoreId};
use happenstance_sync::backup::{BackupFile, Export, Exported, Restore, RestoreError};
use happenstance_sync::{
    Classify, FailureClass, GroupPage, IngestError, IngestGroup, Ingested, MemoryIngestStore,
    SendIngestStore, SendWriteGroupStore, Watermark,
};

use crate::support::{chain, event, full, log_of, restore_into};

/// What an odd call to an [`EveryOther`] store does, once it has done its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Odd {
    /// Answers an error.
    Fails,
    /// Never answers, so that the caller drops the call.
    Hangs,
}

#[derive(Debug, thiserror::Error)]
#[error("this call was an odd one")]
struct OddCall;

impl Classify for OddCall {
    fn class(&self) -> FailureClass {
        FailureClass::Transient
    }
}

/// A store whose every other call goes wrong, starting with the first. The work
/// is done first, which is the harder case: the store changed, or the page was
/// read, and the caller never heard.
#[derive(Debug)]
struct EveryOther {
    inner: MemoryIngestStore,
    calls: AtomicUsize,
    odd: Odd,
}

impl EveryOther {
    fn new(inner: MemoryIngestStore, odd: Odd) -> Self {
        Self {
            inner,
            calls: AtomicUsize::new(0),
            odd,
        }
    }

    async fn answer<T>(&self, answer: T) -> Result<T, OddCall> {
        // Relaxed: one test, one thread, and the count guards nothing else.
        let even = self.calls.fetch_add(1, Ordering::Relaxed) % 2 == 1;
        match self.odd {
            _ if even => Ok(answer),
            Odd::Fails => Err(OddCall),
            Odd::Hangs => core::future::pending().await,
        }
    }
}

impl SendWriteGroupStore for EveryOther {
    type Error = OddCall;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        let page = SendWriteGroupStore::read_groups(&self.inner, after, max_events).await;
        self.answer(page.expect("the inner store reads")).await
    }
}

impl SendIngestStore for EveryOther {
    type Error = OddCall;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        let id = SendIngestStore::store_id(&self.inner).await;
        self.answer(id.expect("the inner store answers")).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        let ingested = SendIngestStore::ingest(&self.inner, groups).await;
        self.answer(ingested.expect("the inner store takes it"))
            .await
            .map_err(IngestError::Store)
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        panic!("a backup asks for no watermark")
    }
}

/// Polls `call` once and drops it. `None` if it had not answered.
fn once<F: Future>(call: F) -> Option<F::Output> {
    match pin!(call).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(answer) => Some(answer),
        Poll::Pending => None,
    }
}

async fn ticks(count: u64) -> MemoryIngestStore {
    let store = MemoryIngestStore::new();
    for _ in 0..count {
        store
            .append(&[event("Ticked", b"t")], None)
            .await
            .expect("the store appends");
    }
    store
}

/// Exports `store`, making each call again when it fails or does not answer, and
/// says how many calls did.
fn export_again(store: &EveryOther) -> (Vec<u8>, BackupFile, usize) {
    let mut again = 0;
    let mut export = loop {
        if let Some(Ok(export)) = once(Export::full(store)) {
            break export.with_page(NonZeroUsize::MIN);
        }
        again += 1;
    };
    let mut bytes = Vec::new();
    loop {
        match once(export.next()) {
            Some(Ok(Exported::Chunk(chunk))) => bytes.extend(chunk),
            Some(Ok(Exported::Done(file))) => return (bytes, file, again),
            Some(Err(_)) | None => again += 1,
        }
    }
}

#[tokio::test]
async fn an_export_call_made_again_leaves_nothing_out_and_repeats_nothing() {
    for odd in [Odd::Fails, Odd::Hangs] {
        let source = ticks(3).await;
        let undisturbed = full(&source).await;
        let store = EveryOther::new(source, odd);

        let (bytes, file, again) = export_again(&store);

        assert_eq!((bytes, file), undisturbed, "{odd:?}");
        // The identity at both ends, and each of the three pages.
        assert_eq!(again, 5, "{odd:?}");
    }
}

#[tokio::test]
async fn a_restore_whose_call_was_dropped_stops_and_a_new_one_finishes() {
    let source = ticks(3).await;
    let (bytes, _) = full(&source).await;
    let target = EveryOther::new(MemoryIngestStore::new(), Odd::Hangs);

    // The first call, a read, hangs before anything is written.
    let mut restore = Restore::new(&target, chain(&[&bytes])).with_batch(NonZeroUsize::MIN, 1);
    assert!(once(restore.feed(&bytes)).is_none());
    assert!(matches!(
        once(restore.feed(&bytes)),
        Some(Err(RestoreError::Stopped))
    ));
    assert!(target.inner.snapshot().is_empty());

    // The second is answered, and the third, a write, lands and then hangs.
    let mut restore = Restore::new(&target, chain(&[&bytes])).with_batch(NonZeroUsize::MIN, 1);
    assert!(once(restore.feed(&bytes)).is_none());
    assert!(matches!(
        once(restore.finish()),
        Some(Err(RestoreError::Stopped))
    ));
    assert_eq!(target.inner.snapshot().len(), 1);

    let restored = restore_into(&target.inner, &[&bytes]).await;
    assert_eq!((restored.already_held, restored.appended), (1, 2));
    assert_eq!(log_of(&target.inner).await, log_of(&source).await);
}
