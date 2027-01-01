//! What is refused, and that nothing was written when it was.

use happenstance_core::EventStore;
use happenstance_sync::backup::{Chain, ChainError, Export, ExportError, FileError, Restore};
use happenstance_sync::backup::{Exported, RestoreError};
use happenstance_sync::{IngestGroup, IngestStore, MemoryIngestStore, WriteGroup};

use crate::support::{
    FixedLog, at, chain, check, check_in, event, full, guard, log_of, minted, restore_into, since,
    store,
};

/// Two writes: enough for a record boundary, small enough to try every byte.
async fn small_file() -> Vec<u8> {
    let source = MemoryIngestStore::new();
    let guard = guard();
    let theirs = [minted(9, 4, 5, event("Shipped", b"a"))];
    source
        .ingest(&[IngestGroup::new(&theirs, &[]).with_guard(Some(&guard))])
        .await
        .expect("the store takes it");
    source
        .append(&[event("Opened", b"b").with_metadata(&b"m"[..])], None)
        .await
        .expect("the store appends");
    full(&source).await.0
}

#[tokio::test]
async fn a_change_to_any_one_byte_is_refused() {
    let bytes = small_file().await;
    assert!(check(&bytes).is_ok(), "the control: unchanged, it is whole");
    for offset in 0..bytes.len() {
        for bit in 0..8 {
            let mut damaged = bytes.clone();
            damaged[offset] ^= 1 << bit;
            assert!(
                check(&damaged).is_err(),
                "bit {bit} of byte {offset} flipped"
            );
        }
    }
}

#[tokio::test]
async fn a_file_cut_at_any_length_is_incomplete() {
    let bytes = small_file().await;
    for len in 0..bytes.len() {
        assert_eq!(
            check(&bytes[..len]),
            Err(FileError::Incomplete),
            "cut to {len} bytes"
        );
        assert_eq!(check_in(&bytes[..len], 10), Err(FileError::Incomplete));
    }
}

#[tokio::test]
async fn bytes_after_the_end_are_refused() {
    let mut bytes = small_file().await;
    bytes.push(b'\n');
    assert_eq!(check(&bytes), Err(FileError::Incomplete));
}

#[tokio::test]
async fn other_files_and_newer_ones_are_named_for_what_they_are() {
    assert_eq!(check(b"PK\x03\x04"), Err(FileError::NotABackup));
    assert_eq!(check(&[b'x'; 500]), Err(FileError::NotABackup));

    let mut newer = small_file().await;
    newer[8] = 2;
    assert!(matches!(
        check(&newer),
        Err(FileError::UnsupportedVersion { found: 2, .. })
    ));
}

#[tokio::test]
async fn a_chain_with_a_file_missing_repeated_swapped_or_foreign_is_refused() {
    let source = MemoryIngestStore::new();
    let tick = [event("Ticked", b"t")];
    source.append(&tick, None).await.expect("the store appends");
    let (_, a) = full(&source).await;
    source.append(&tick, None).await.expect("the store appends");
    let (_, b) = since(&source, a.end()).await;
    source.append(&tick, None).await.expect("the store appends");
    let (_, c) = since(&source, b.end()).await;
    let foreign = full(&MemoryIngestStore::new()).await.1;

    assert!(Chain::new([a, b, c]).is_ok(), "the control");
    assert_eq!(Chain::new([]), Err(ChainError::Empty));
    assert_eq!(Chain::new([b, c]), Err(ChainError::MissingBeginning));
    for (files, number) in [
        (vec![a, c], 2),
        (vec![a, b, b, c], 3),
        (vec![a, c, b], 2),
        (vec![a, b, a], 3),
    ] {
        assert!(
            matches!(Chain::new(files), Err(ChainError::DoesNotFollow { file, .. }) if file == number)
        );
    }
    assert!(matches!(
        Chain::new([a, foreign]),
        Err(ChainError::AnotherStore { file: 2, .. })
    ));
}

#[tokio::test]
async fn a_store_with_other_events_is_refused_and_left_as_it_was() {
    let bytes = small_file().await;
    let target = MemoryIngestStore::new();
    target
        .append(&[event("Mine", b"")], None)
        .await
        .expect("the store appends");
    let before = target.snapshot();

    let mut restore = Restore::new(&target, chain(&[&bytes]));
    let refused = restore.feed(&bytes).await;

    assert!(matches!(
        refused,
        Err(RestoreError::StoreDiffers { write, .. }) if write == at(1)
    ));
    assert_eq!(target.snapshot(), before);
    // Going on would restore the second write and leave out the first.
    assert!(matches!(
        restore.feed(&[]).await,
        Err(RestoreError::Stopped)
    ));
    assert!(matches!(restore.finish().await, Err(RestoreError::Stopped)));
}

#[tokio::test]
async fn a_comparison_names_the_first_missing_write() {
    let bytes = small_file().await;
    let empty = MemoryIngestStore::new();
    let mut comparison = Restore::comparing(&empty, chain(&[&bytes]));
    assert!(matches!(
        comparison.feed(&bytes).await,
        Err(RestoreError::MissingFromStore { write, .. }) if write == at(1)
    ));
    assert!(empty.snapshot().is_empty());
}

#[tokio::test]
async fn an_event_the_store_removed_is_reported_not_left_out_in_silence() {
    let bytes = small_file().await;
    let target = MemoryIngestStore::new();
    restore_into(&target, &[&bytes]).await;
    let held: Vec<_> = target
        .snapshot()
        .iter()
        .map(|event| event.position)
        .collect();
    assert_eq!(target.remove(&held), 2);

    let mut restore = Restore::new(&target, chain(&[&bytes]));
    restore.feed(&bytes).await.expect("nothing written yet");
    assert!(matches!(
        restore.finish().await,
        Err(RestoreError::Skipped { skipped: 2, .. })
    ));
}

#[tokio::test]
async fn bytes_that_are_not_the_checked_ones_are_refused() {
    let (one, two) = (small_file().await, small_file().await);
    let target = MemoryIngestStore::new();

    // Another whole file, then one that stops early, then one with a tail.
    let mut restore = Restore::new(&target, chain(&[&one]));
    assert!(matches!(
        restore.feed(&two).await,
        Err(RestoreError::NotTheCheckedFile { file: 1, .. })
    ));
    let mut restore = Restore::new(&target, chain(&[&one]));
    restore
        .feed(&one[..one.len() - 1])
        .await
        .expect("so far so good");
    assert!(matches!(
        restore.finish().await,
        Err(RestoreError::Unfinished { file: 1, .. })
    ));
    let mut restore = Restore::new(&target, chain(&[&one]));
    let mut longer = one.clone();
    longer.push(0);
    assert!(matches!(
        restore.feed(&longer).await,
        Err(RestoreError::PastTheEnd)
    ));
    assert!(target.snapshot().is_empty(), "none of the three wrote");
}

#[tokio::test]
async fn a_store_that_was_re_minted_cannot_continue_its_old_chain() {
    let groups = vec![WriteGroup::new(
        at(1),
        None,
        minted(1, 1, 0, event("Opened", b"")),
    )];
    let source = FixedLog::new(store(1), groups);
    let (_, file) = full(&source).await;

    // Between two files, and between two chunks of one.
    let mut running = Export::full(&source).await.expect("an identity");
    *source.id.lock().expect("not poisoned") = store(2);
    assert!(matches!(
        Export::following(&source, file.end()).await,
        Err(ExportError::StoreChanged { expected, found, .. })
            if expected == store(1) && found == store(2)
    ));
    let error = loop {
        match running.next().await {
            Ok(Exported::Chunk(_)) => {}
            Ok(Exported::Done(_)) => panic!("two logs closed as one file"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, ExportError::StoreChanged { .. }));
}

#[tokio::test]
async fn a_guard_with_a_boundary_is_kept_in_the_file_and_not_by_the_target() {
    // A store of 0.8 kept such a guard; from 0.9 none does (SY-6). It must not
    // make a restored store look different from its backup.
    let bounded = guard().after_every_guard(at(3));
    let source = FixedLog::new(
        store(1),
        vec![WriteGroup::new(
            at(1),
            Some(bounded),
            minted(1, 1, 0, event("Opened", b"")),
        )],
    );
    let (bytes, _) = full(&source).await;
    let target = MemoryIngestStore::new();
    restore_into(&target, &[&bytes]).await;

    assert_eq!(log_of(&target).await[0].0, None);
    assert_eq!(restore_into(&target, &[&bytes]).await.already_held, 1);
    // Nor make the old store, which still holds it, look different.
    let mut comparison = Restore::comparing(&source, chain(&[&bytes]));
    comparison.feed(&bytes).await.expect("it compares");
    let compared = comparison.finish().await.expect("it is equal");
    assert_eq!(compared.already_held, 1);
}
