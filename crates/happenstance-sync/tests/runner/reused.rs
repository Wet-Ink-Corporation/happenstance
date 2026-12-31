//! SY-42 at the runner: a device that went back past an event it had synced
//! and then appended, so both sides hold a different event under one identity
//! (#572).

use std::collections::BTreeSet;

use happenstance_core::{EventId, EventStore, RecordedAt};
use happenstance_sync::runner::{Edge, EdgeState, StepError};
use happenstance_sync::{
    EventGroup, MemoryIngestStore, MemorySyncPeer, PeerLimits, ReplicatedEvent, SyncPeer,
};

use super::{FAR, LOCAL, ORIGIN, append_local, append_sized, event, foreign, ids, position};

/// A far side that took the device's first event before the device lost it,
/// and another store's event after it.
fn far_side_holding_the_lost_event(limits: PeerLimits) -> (MemorySyncPeer, EventId) {
    let peer = MemorySyncPeer::with_limits(FAR, limits);
    let lost = ReplicatedEvent::new(
        EventId::new(LOCAL, position(1)),
        RecordedAt::from_millis(1_800_000_000_000),
        event(b"lost"),
    );
    let id = lost.id;
    for sent in [lost, foreign(ORIGIN, 1)] {
        peer.seed(EventGroup::new(None, vec![sent]))
            .expect("an unpoisoned peer");
    }
    (peer, id)
}

/// Rejects the runner `0.8.0` shipped, whose edge reported itself synced and
/// said nothing, and one that halts the edge over a clash nothing repairs.
#[tokio::test]
async fn a_reused_identity_is_reported_and_the_edge_keeps_syncing() {
    let (peer, reused) = far_side_holding_the_lost_event(PeerLimits::minimum());
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 1).await;
    let kept = store.snapshot();
    let mut edge = Edge::new();

    let stepped = edge.step(&peer, &store).await.expect("an in-memory step");

    let expected = BTreeSet::from([reused]);
    assert_eq!(stepped.ingested.diverged, expected);
    assert_eq!(edge.status().diverged, expected);
    assert_eq!(edge.status().state, EdgeState::Running);
    assert!(edge.status().is_synced(), "a clash is not unfinished work");
    let log = store.snapshot();
    assert!(log.starts_with(&kept), "the local event is untouched");
    assert_eq!(
        ids(&log),
        [reused, foreign(ORIGIN, 1).id],
        "what was behind the clash landed"
    );

    // The remedy the report is for: append what this side holds again.
    let again = store
        .append(&[event(b"x")], None)
        .await
        .expect("an in-memory append does not fail");
    let next = edge.step(&peer, &store).await.expect("an in-memory step");
    assert_eq!(next.ingested.diverged, BTreeSet::new());
    assert_eq!(edge.status().diverged, expected, "the edge keeps the clash");
    let far = peer.pull(None).await.expect("an in-memory pull");
    assert!(
        far.batch
            .events()
            .any(|held| held.id == EventId::new(LOCAL, again)),
        "the copy reached the far side under its fresh identity"
    );
}

/// Rejects a runner that records the clash when the step returns: a push that
/// fails after the pull landed would lose it, and the token has moved past it.
#[tokio::test]
async fn a_push_that_fails_does_not_lose_the_clash_the_pull_found() {
    let mut limits = PeerLimits::minimum();
    // Room for what the far side holds, and not for the local event.
    limits.max_batch_bytes = 16;
    let (peer, reused) = far_side_holding_the_lost_event(limits);
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_sized(&store, &[17]).await;
    let mut edge = Edge::new();

    let outcome = edge.step(&peer, &store).await;

    assert!(
        matches!(outcome, Err(StepError::Push(_))),
        "the pull lands and the push is refused: {outcome:?}"
    );
    assert_eq!(edge.status().diverged, BTreeSet::from([reused]));
}
