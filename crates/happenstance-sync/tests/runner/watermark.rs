//! Where the watermark lives (SY-31, #143): through the projection port,
//! under the reserved id the far side's identity names, in the caller's batch.
//!
//! The projection store is `happenstance-core`'s `MemoryProjectionStore`, whose
//! batch takes rows by an inherent `write`, standing in for a read model the
//! caller writes beside the watermark.

use happenstance_core::{
    Authority, Checkpoint, CommitError, MemoryProjectionStore, ProjectionId, ProjectionStore,
};
use happenstance_sync::runner::{Edge, LoadWatermarkError, Watermark};
use happenstance_sync::{MemoryIngestStore, MemorySyncPeer};

use super::{FAR, LOCAL, append_local, position};

/// Rejects a watermark minted before the far side has named itself, or before
/// anything was confirmed: neither can be kept under SY-31's id.
#[test]
fn an_edge_has_a_watermark_once_it_knows_its_peer_and_a_confirmed_position() {
    let fresh: Edge<()> = Edge::new();
    let unnamed: Edge<()> = Edge::resuming(Some(position(7)), None);
    let unconfirmed: Edge<()> = Edge::new().with_responder(FAR);
    let both: Edge<()> = Edge::resuming(Some(position(7)), None).with_responder(FAR);

    assert_eq!(fresh.watermark(), None);
    assert_eq!(unnamed.watermark(), None);
    assert_eq!(unconfirmed.watermark(), None);
    assert_eq!(both.watermark(), Some(Watermark::new(FAR, position(7))));
}

/// Rejects a watermark kept under an application id, or one that two peers
/// would share.
#[test]
fn a_watermark_is_kept_under_its_peers_reserved_id() {
    let watermark = Watermark::new(FAR, position(3));

    assert_eq!(watermark.id(), ProjectionId::sync_watermark(FAR));
    assert_ne!(
        watermark.id(),
        Watermark::new(LOCAL, position(3)).id(),
        "two peers, two ids"
    );
    assert_eq!(
        (watermark.peer(), watermark.confirmed()),
        (FAR, position(3))
    );
}

/// Rejects a commit that writes the watermark apart from the caller's rows:
/// both land in one commit, and a fresh read sees both.
#[tokio::test]
async fn a_watermark_commits_in_the_callers_batch() {
    let store = MemoryProjectionStore::new();
    let watermark = Watermark::new(FAR, position(5));
    let mut batch = store.open();
    batch.write("schedule:today", 2);

    watermark
        .commit(&store, batch)
        .await
        .expect("an in-memory commit lands");

    assert_eq!(store.get("schedule:today"), Some(2));
    assert_eq!(
        store
            .checkpoint(&ProjectionId::sync_watermark(FAR))
            .await
            .expect("an in-memory read"),
        Checkpoint::Live {
            through: position(5)
        }
    );
    assert_eq!(
        Watermark::load(&store, FAR)
            .await
            .expect("an in-memory read"),
        Some(watermark)
    );
}

/// Rejects a watermark that moves backwards: the port's regression check
/// holds for it as for any projection, and the caller's rows stay out.
#[tokio::test]
async fn a_stale_watermark_is_refused_and_its_rows_with_it() {
    let store = MemoryProjectionStore::new();
    Watermark::new(FAR, position(9))
        .commit(&store, store.open())
        .await
        .expect("the first commit lands");
    let mut stale = store.open();
    stale.write("schedule:stale", 1);

    let refused = Watermark::new(FAR, position(4)).commit(&store, stale).await;

    assert!(
        matches!(
            refused,
            Err(CommitError::CheckpointRegression { current, attempted })
                if current == position(9) && attempted == position(4)
        ),
        "{refused:?}"
    );
    assert_eq!(store.get("schedule:stale"), None);
}

/// A peer never synced has no watermark, and that is not an error.
#[tokio::test]
async fn an_unwritten_watermark_loads_as_none() {
    let store = MemoryProjectionStore::new();

    let loaded = Watermark::load(&store, FAR).await;

    assert_eq!(loaded, Ok(None));
}

/// Rejects a load that reads a rebuilding checkpoint as a confirmation: the
/// runner never writes one, so it is refused rather than resumed from.
#[tokio::test]
async fn a_rebuilding_checkpoint_under_the_id_is_refused() {
    let store = MemoryProjectionStore::new();
    store
        .commit(
            store.open(),
            &ProjectionId::sync_watermark(FAR),
            position(2),
            Authority::Rebuilding,
        )
        .await
        .expect("an in-memory commit lands");

    let loaded = Watermark::load(&store, FAR).await;

    assert_eq!(
        loaded,
        Err(LoadWatermarkError::NotLive(Checkpoint::Rebuilding {
            through: position(2)
        }))
    );
}

/// A restored edge resumes from the watermark and knows its peer, so its
/// first answer from another store stops it.
#[test]
fn a_restored_edge_resumes_from_the_watermark_and_pins_its_peer() {
    let watermark = Watermark::new(FAR, position(11));

    let edge: Edge<()> = Edge::restored(watermark);

    assert_eq!(edge.status().confirmed, Some(position(11)));
    assert_eq!(edge.status().responder, Some(FAR));
    assert_eq!(edge.resume_token(), None);
    assert_eq!(edge.watermark(), Some(watermark));
}

/// A restart that kept the token reads nothing twice (#602), where one that
/// kept only the watermark reads the far side's log again. Rejects a
/// `with_resume_token` that drops the token, or the watermark beside it.
#[tokio::test]
async fn a_restored_edge_given_its_token_reads_nothing_twice() {
    let peer = MemorySyncPeer::new(FAR);
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 3).await;
    let mut first = Edge::new();
    first.step(&peer, &store).await.expect("a first step");
    // The second step pulls the far side's copy of the first push, so the
    // token it leaves is past everything the far side holds.
    first.step(&peer, &store).await.expect("a second step");
    // An in-memory peer never names its store, so the caller does.
    let confirmed = first.status().confirmed.expect("the push was confirmed");
    let watermark = Watermark::new(FAR, confirmed);
    let token = first.resume_token().copied().expect("a pull gave a token");
    drop(first);

    let mut without = Edge::restored(watermark);
    let reread = without.step(&peer, &store).await.expect("a step");
    let mut with = Edge::restored(watermark).with_resume_token(token);
    let resumed = with.step(&peer, &store).await.expect("a step");

    assert_eq!(reread.ingested.skipped, 3, "the whole log, again");
    assert_eq!(resumed.ingested.skipped, 0, "nothing, again");
    assert_eq!(resumed.pushed, 0, "the watermark was kept too");
    assert_eq!(with.watermark(), Some(watermark));
    assert!(with.status().is_synced());
}

/// A token saved before the last pull still loses nothing: the edge reads a
/// little again and ingest skips it. Rejects a restart that trusts the token
/// further than it says.
#[tokio::test]
async fn an_older_token_reads_again_and_loses_nothing() {
    let peer = MemorySyncPeer::new(FAR);
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 2).await;
    let mut first = Edge::new();
    first.step(&peer, &store).await.expect("a first step");
    first.step(&peer, &store).await.expect("a second step");
    let older = first.resume_token().copied().expect("a pull gave a token");
    append_local(&store, 1).await;
    first.step(&peer, &store).await.expect("a third step");
    first.step(&peer, &store).await.expect("a fourth step");
    let confirmed = first.status().confirmed.expect("the push was confirmed");
    let watermark = Watermark::new(FAR, confirmed);

    let mut resumed = Edge::restored(watermark).with_resume_token(older);
    let stepped = resumed.step(&peer, &store).await.expect("a step");

    assert_eq!(
        stepped.ingested.skipped, 1,
        "only what came after the token"
    );
    assert_eq!(stepped.ingested.appended, 0);
    assert!(resumed.status().is_synced());
}
