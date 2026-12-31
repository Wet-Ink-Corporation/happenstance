//! Version 1 of the file, kept: every later build must still restore it.
//!
//! `tests/files/v1.hpsb` was written once, when version 1 was decided, and is
//! never written again. If the second test fails, the encoder changed: that is a
//! new version number, and the first test must keep passing beside it.

use happenstance_core::Tags;
use happenstance_sync::{MemoryIngestStore, WriteGroup};

use crate::support::{
    FixedLog, at, check, event, full, guard, log_of, minted, restore_into, store,
};

const V1: &[u8] = include_bytes!("../files/v1.hpsb");

/// The log `v1.hpsb` holds. It uses every field of the layout: own and foreign
/// origins, a guard with and without boundaries, a two-byte number, a gap,
/// metadata present, empty and absent, tags, and a time before 1970.
fn log() -> Vec<WriteGroup> {
    let tags = Tags::from_pairs([("course", "c1"), ("naïve", "ø")]).expect("valid tags");
    let mut second = WriteGroup::new(
        at(300),
        Some(guard()),
        minted(2, 7, -1, event("Shipped", b"\x00\xff")),
    );
    second.push(minted(2, 9, 1_700_000_000_000, event("Shipped", b"")));
    second.push(minted(
        1,
        302,
        1_700_000_000_001,
        event("Refunded", b"answer").with_metadata(&b""[..]),
    ));
    vec![
        WriteGroup::new(
            at(1),
            None,
            minted(
                1,
                1,
                1_699_999_999_999,
                event("Opened", b"{}")
                    .with_tags(tags)
                    .with_metadata(&b"trace"[..]),
            ),
        ),
        second,
        WriteGroup::new(
            at(303),
            Some(guard().after_every_guard(at(200))),
            minted(3, 1, 0, event("Closed", b"last")),
        ),
    ]
}

#[tokio::test]
async fn a_version_1_file_still_restores() {
    let file = check(V1).expect("version 1 is still read");
    assert_eq!(file.store(), store(1));
    assert_eq!((file.groups(), file.events()), (3, 5));
    assert_eq!(file.end().position(), Some(at(303)));

    let target = MemoryIngestStore::new();
    restore_into(&target, &[V1]).await;

    let written: Vec<_> = log().iter().map(|group| group.events().to_vec()).collect();
    let guards = [None, Some(guard()), None];
    assert_eq!(
        log_of(&target).await,
        guards.into_iter().zip(written).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn this_build_still_writes_version_1_byte_for_byte() {
    let (bytes, _) = full(&FixedLog::new(store(1), log())).await;
    assert_eq!(bytes, V1);
}
