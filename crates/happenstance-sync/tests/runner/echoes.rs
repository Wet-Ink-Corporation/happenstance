//! An oversized group the edge pulled is not offered back (#565, SY-41).
//!
//! The far side is a `StoreSyncPeer`, which refuses a push over its declared
//! event count; `MemorySyncPeer` refuses on bytes alone, so it would take the
//! echo and prove nothing. The far store's own writer is not held to the
//! peer's limits, which is how an oversized group gets onto its log.

use happenstance_core::{EventStore, SequencePosition};
use happenstance_sync::runner::{Edge, EdgeState, Phase, StepError};
use happenstance_sync::{FailureClass, MemoryIngestStore, StoreResume, StoreSyncPeer};

use super::probe::Shared;
use super::{FAR, LOCAL, batches_of, event};

type Far = StoreSyncPeer<Shared, Shared>;

/// The events one push may carry here; an append of one more is oversized.
const LIMIT: usize = 2;

/// The most steps a test takes before it decides the edge will never sync
/// (H-13): far above what any arrangement here needs.
const MAX_STEPS: usize = 32;

/// A peer declaring [`LIMIT`] events a batch, and the store behind it.
fn far() -> (Far, Shared) {
    let store = Shared::new(FAR);
    let peer = StoreSyncPeer::with_limits(store.clone(), store.clone(), batches_of(LIMIT));
    (peer, store)
}

/// One append of `count` events, and the position of its first.
async fn append(store: &MemoryIngestStore, count: usize) -> SequencePosition {
    let events: Vec<_> = (0..count).map(|_| event(b"x")).collect();
    store
        .append(&events, None)
        .await
        .expect("an in-memory append does not fail");
    let log = store.snapshot();
    log.get(log.len() - count)
        .expect("the append landed")
        .position
}

/// Steps until the edge reports synced; every step must succeed.
async fn sync(edge: &mut Edge<StoreResume>, far: &Far, local: &MemoryIngestStore) {
    for _ in 0..MAX_STEPS {
        edge.step(far, local).await.expect("a step");
        if edge.status().is_synced() {
            return;
        }
    }
    panic!("not synced in {MAX_STEPS} steps: {:?}", edge.status());
}

/// Rejects the runner that hands an oversized group straight back: the far
/// side refuses it, the edge parks, and nothing after it syncs in either
/// direction.
#[tokio::test]
async fn an_oversized_group_the_far_side_sent_does_not_park_the_edge() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT + 1).await;
    append(&hub.0, 1).await;
    let mut edge = Edge::new();

    sync(&mut edge, &far, &local).await;
    append(&local, 1).await;
    append(&hub.0, 1).await;
    sync(&mut edge, &far, &local).await;

    assert_eq!(local.snapshot().len(), LIMIT + 4);
    assert_eq!(hub.0.snapshot().len(), LIMIT + 4);
    assert_eq!(edge.status().last_failure, None);
}

/// Passing over an echo is not the end of the step's push: what is behind it
/// goes in the same step. Rejects a runner that passes the echo and returns,
/// which moves nothing and so ends `Edge::run` with a backlog left.
#[tokio::test]
async fn what_lies_behind_the_echo_is_pushed_in_the_same_step() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT + 1).await;
    sync(&mut Edge::new(), &far, &local).await;
    append(&local, 1).await;
    // A new edge, so the echo is back above its watermark with the local
    // append behind it.
    let mut edge = Edge::new();

    let stepped = edge.step(&far, &local).await.expect("one step");

    assert_eq!(stepped.pushed, 1);
    assert!(edge.status().is_synced(), "{:?}", edge.status());
}

/// A process that died between landing an oversized group and passing it over
/// has forgotten where the group came from. Rebuilt from its watermark, which
/// carries no token, the edge learns it again before it offers it.
///
/// Rejects a runner that offers an unknown oversized group while the pull has
/// not caught up: this one parks on its first step, on every restart.
#[tokio::test]
async fn an_edge_rebuilt_from_its_watermark_learns_the_echo_again() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT).await;
    append(&hub.0, LIMIT + 1).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    let confirmed = local.snapshot().first().map(|row| row.position);

    let mut rebuilt = Edge::resuming(confirmed, None);
    sync(&mut rebuilt, &far, &local).await;

    assert_eq!(rebuilt.status().last_failure, None);
}

/// The exception is for echoes only: an oversized group this store wrote is
/// still offered, alone, and the far side's refusal parks the edge where an
/// operator can see it. Rejects a runner that passes over whatever it cannot
/// push, which would lose the group in silence.
#[tokio::test]
async fn an_oversized_group_written_here_is_still_offered_and_parks() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT + 1).await;
    let written_here = append(&local, LIMIT + 1).await;
    let mut edge = Edge::new();

    let mut outcome = Ok(());
    for _ in 0..MAX_STEPS {
        outcome = edge.step(&far, &local).await.map(drop);
        if outcome.is_err() {
            break;
        }
    }

    assert!(matches!(outcome, Err(StepError::Push(_))), "{outcome:?}");
    assert!(
        matches!(
            edge.status().state,
            EdgeState::Parked(failure)
                if failure.phase == Phase::Push && failure.class == FailureClass::Split
        ),
        "{:?}",
        edge.status()
    );
    assert!(
        edge.status().confirmed < Some(written_here),
        "the watermark never passes a group the far side does not hold"
    );
}
