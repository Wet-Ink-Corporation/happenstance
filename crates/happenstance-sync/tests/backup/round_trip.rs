//! What goes in comes back: one file, a chain of them, and a restore run twice.

use core::num::NonZeroUsize;
use core::sync::atomic::AtomicUsize;

use happenstance_core::{Event, EventStore, Tags};
use happenstance_sync::backup::{BackupEnd, Export, Exported, Restore, RestoreError};
use happenstance_sync::{IngestError, IngestGroup, IngestStore, MemoryIngestStore};

use crate::support::{
    FailsAfter, chain, check_in, drain, event, full, guard, log_of, minted, restore_into, since,
};

/// A store that wrote for itself and took writes from another: single events
/// and batches, tags, metadata empty and absent, a guard, and a time before 1970.
async fn busy_store() -> MemoryIngestStore {
    let store = MemoryIngestStore::new();
    let tags = Tags::from_pairs([("course", "c1"), ("student", "s9")]).expect("valid tags");
    append(&store, &[event("Opened", b"\x00\xff{}").with_tags(tags)]).await;
    append(
        &store,
        &[
            event("Joined", b"").with_metadata(&b"trace"[..]),
            event("Joined", b"two").with_metadata(&b""[..]),
        ],
    )
    .await;
    let guard = guard();
    let theirs = [
        minted(9, 40, -86_400_000, event("Shipped", b"a")),
        minted(9, 41, 1_700_000_000_000, event("Shipped", b"b")),
    ];
    let answer = [event("Refunded", b"answer")];
    store
        .ingest(&[IngestGroup::new(&theirs, &answer).with_guard(Some(&guard))])
        .await
        .expect("the store takes it");
    store
}

async fn append(store: &MemoryIngestStore, events: &[Event]) {
    store.append(events, None).await.expect("the store appends");
}

#[tokio::test]
async fn a_restored_store_holds_the_same_writes_with_identity_time_and_guard() {
    let source = busy_store().await;
    let (bytes, file) = full(&source).await;
    assert_eq!((file.groups(), file.events()), (3, 6));

    let target = MemoryIngestStore::new();
    let restored = restore_into(&target, &[&bytes]).await;

    assert_eq!((restored.appended, restored.already_held), (6, 0));
    assert!(!restored.store_goes_on);
    assert_eq!(log_of(&target).await, log_of(&source).await);
}

#[tokio::test]
async fn chunks_of_any_size_read_the_same() {
    let source = busy_store().await;
    let (bytes, file) = full(&source).await;

    for size in [1, 2, 7, 64, 65, 66, 67, 68, 131, 132, 133] {
        assert_eq!(check_in(&bytes, size), Ok(file), "checked {size} at a time");
        let target = MemoryIngestStore::new();
        let mut restore = Restore::new(&target, chain(&[&bytes]));
        for part in bytes.chunks(size) {
            restore.feed(part).await.expect("the part is taken");
        }
        restore.finish().await.expect("the restore finishes");
        assert_eq!(log_of(&target).await, log_of(&source).await);
    }
}

#[tokio::test]
async fn incremental_files_join_with_no_gap_and_no_overlap() {
    let source = busy_store().await;
    let (first, first_file) = full(&source).await;

    append(&source, &[event("Closed", b"1"), event("Closed", b"2")]).await;
    let (second, second_file) = since(&source, first_file.end()).await;
    // A quiet day still makes a link, and the next file follows that one.
    let (third, third_file) = since(&source, second_file.end()).await;
    append(&source, &[event("Opened", b"3")]).await;
    let (fourth, fourth_file) = since(&source, third_file.end()).await;

    assert_eq!(second_file.events(), 2);
    assert_eq!(third_file.events(), 0);
    assert_eq!(fourth_file.events(), 1);
    let target = MemoryIngestStore::new();
    let restored = restore_into(&target, &[&first, &second, &third, &fourth]).await;
    assert_eq!(restored.appended, 9);
    assert_eq!(log_of(&target).await, log_of(&source).await);
}

#[tokio::test]
async fn an_empty_log_is_a_whole_backup_and_can_be_followed() {
    let source = MemoryIngestStore::new();
    let (first, first_file) = full(&source).await;
    append(&source, &[event("Opened", b"1")]).await;
    let (second, _) = since(&source, first_file.end()).await;

    let target = MemoryIngestStore::new();
    assert_eq!(restore_into(&target, &[&first]).await.appended, 0);
    assert_eq!(restore_into(&target, &[&first, &second]).await.appended, 1);
    assert_eq!(log_of(&target).await, log_of(&source).await);
}

#[tokio::test]
async fn an_end_survives_being_stored() {
    let source = busy_store().await;
    let (_, file) = full(&source).await;
    let stored = file.end().to_bytes();

    // An application keeps these bytes across releases, so their order is as
    // fixed as the file's: the store, the position, the checksum.
    let position = file.end().position().expect("the log is not empty");
    let laid_out = [
        &file.store().to_bytes()[..],
        &position.get().to_le_bytes(),
        &file.end().checksum(),
    ];
    assert_eq!(stored[..], laid_out.concat());
    assert_eq!(BackupEnd::from_bytes(&stored), Some(file.end()));
    assert_eq!(BackupEnd::from_bytes(&stored[1..]), None);
    let (_, empty) = full(&MemoryIngestStore::new()).await;
    assert_eq!(
        BackupEnd::from_bytes(&empty.end().to_bytes()),
        Some(empty.end())
    );
}

#[tokio::test]
async fn a_long_log_exports_as_a_chain_of_stopped_files() {
    let source = MemoryIngestStore::new();
    for _ in 0..7 {
        append(&source, &[event("Ticked", b"t")]).await;
    }

    let two = NonZeroUsize::new(2).expect("not 0");
    let mut files = Vec::new();
    let mut end = None;
    loop {
        let begun = match end {
            None => Export::full(&source).await,
            Some(end) => Export::following(&source, end).await,
        };
        let mut export = begun.expect("the same store").with_page(two);
        // The header, then one page.
        let mut bytes = Vec::new();
        for _ in 0..2 {
            if let Exported::Chunk(chunk) = export.next().await.expect("the store reads") {
                bytes.extend(chunk);
            }
        }
        export.stop();
        let caught_up = export.is_caught_up();
        let (rest, file) = drain(export).await;
        bytes.extend(rest);
        files.push(bytes);
        end = Some(file.end());
        if caught_up {
            break;
        }
    }

    assert_eq!(files.len(), 4);
    let files: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let target = MemoryIngestStore::new();
    assert_eq!(restore_into(&target, &files).await.appended, 7);
    assert_eq!(log_of(&target).await, log_of(&source).await);
}

#[tokio::test]
async fn an_export_stopped_before_it_began_is_an_empty_file() {
    let source = busy_store().await;
    let mut export = Export::full(&source).await.expect("an identity");
    export.stop();
    assert_eq!(drain(export).await.1.events(), 0);
}

#[tokio::test]
async fn an_interrupted_restore_run_again_finishes_the_job() {
    let source = busy_store().await;
    let (bytes, _) = full(&source).await;
    let target = FailsAfter {
        inner: MemoryIngestStore::new(),
        calls: AtomicUsize::new(2),
    };

    // One write a batch, so two of the three writes land and the third fails.
    let mut first = Restore::new(&target, chain(&[&bytes])).with_batch(NonZeroUsize::MIN, 1);
    let mut outcome = first.feed(&bytes).await;
    if outcome.is_ok() {
        outcome = first.finish().await.map(|_| ());
    }
    assert!(matches!(
        outcome,
        Err(RestoreError::Ingest(IngestError::ExceedsStoreLimit { .. }))
    ));
    assert_eq!(target.inner.snapshot().len(), 3);

    let restored = restore_into(&target.inner, &[&bytes]).await;
    assert_eq!((restored.already_held, restored.appended), (3, 3));
    assert_eq!(log_of(&target).await, log_of(&source).await);
}

#[tokio::test]
async fn a_comparison_accepts_the_restored_store_and_the_live_one() {
    let source = busy_store().await;
    let (bytes, _) = full(&source).await;
    let target = MemoryIngestStore::new();
    restore_into(&target, &[&bytes]).await;
    append(&source, &[event("Opened", b"since")]).await;

    for (store, goes_on) in [(&target, false), (&source, true)] {
        let before = store.snapshot();
        let mut comparison = Restore::comparing(store, chain(&[&bytes]));
        comparison.feed(&bytes).await.expect("it compares");
        let compared = comparison.finish().await.expect("it is equal");
        assert_eq!((compared.already_held, compared.appended), (6, 0));
        assert_eq!(compared.store_goes_on, goes_on);
        assert_eq!(store.snapshot(), before, "a comparison writes nothing");
    }
}
