//! A push that can never land parks the push alone, and the edge goes on
//! pulling (#454).
//!
//! The far side here refuses every push for good. What another store wrote
//! still has to arrive, so each test seeds the far side after the refusal and
//! looks for it in the local log.

use core::num::NonZeroU32;
use core::time::Duration;

use happenstance_core::StoreLimit;
use happenstance_sync::runner::{
    Backoff, Edge, EdgeState, Failure, Pending, Phase, StepError, StopCause,
};
use happenstance_sync::{
    EventGroup, FailureClass, MemoryIngestStore, MemoryResume, MemorySyncPeer, Waiting,
};

use super::probe::{ProbePeer, ProbeStore, Recorded};
use super::{FAR, LOCAL, ORIGIN, append_local, batches_of, foreign};

const REFUSED: Failure = Failure::new(Phase::Push, FailureClass::Park);

/// Three delays, then it gives up.
fn backoff() -> Backoff {
    Backoff::new(Duration::from_millis(100), Duration::from_secs(30), 0x5EED)
        .expect("the base is below the cap")
        .with_attempts(NonZeroU32::MIN.saturating_add(2))
}

/// Puts one more event of a third store on the far side.
fn arrives(peer: &ProbePeer, at: u64) {
    peer.inner
        .seed(EventGroup::new(None, vec![foreign(ORIGIN, at)]))
        .expect("an unpoisoned peer");
}

/// An edge whose one push was refused for good, with the far side holding
/// nothing yet.
async fn push_parked(class: FailureClass) -> (ProbePeer, ProbeStore, Edge<MemoryResume>) {
    let peer = ProbePeer::new(MemorySyncPeer::new(FAR));
    peer.fail_push.set(Some(class));
    let store = ProbeStore::new(MemoryIngestStore::with_store_id(LOCAL));
    append_local(&store.inner, 1).await;
    let mut edge = Edge::new();
    let refused = edge.step(&peer, &store).await;
    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    (peer, store, edge)
}

/// Rejects the runner before this one, which parked the whole edge, so one
/// write the far side could never take cut the device off from everyone
/// else's; and one that offers the refused group again on each step.
#[tokio::test]
async fn an_edge_goes_on_pulling_while_its_push_is_parked() {
    for class in [FailureClass::Park, FailureClass::Split] {
        let (peer, store, mut edge) = push_parked(class).await;
        let cause = Failure::new(Phase::Push, class);
        assert_eq!(edge.status().state, EdgeState::PushParked(cause));

        for at in 1..=3 {
            arrives(&peer, at);
            let stepped = edge.step(&peer, &store).await.expect("the pull goes on");
            assert_eq!((stepped.ingested.appended, stepped.pushed), (1, 0));
        }

        assert_eq!(store.inner.snapshot().len(), 4, "one local, three pulled");
        assert_eq!(peer.offered.borrow().len(), 1, "offered once, never again");
        assert_eq!(store.read_limits.borrow().len(), 1, "nor read again");
        let status = edge.status();
        assert_eq!(status.state, EdgeState::PushParked(cause));
        assert_eq!(status.confirmed, None);
        assert_eq!(status.waiting, Waiting::Nothing);
        assert!(!status.is_synced(), "a write is still stuck here");
    }
}

/// The count is as old as the last read, and events arrive after it. Rejects
/// a status that goes on saying exactly one while four are unconfirmed.
#[tokio::test]
async fn a_parked_push_reports_its_backlog_as_a_lower_bound() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    assert_eq!(edge.status().pending, Pending::Exactly(1));
    arrives(&peer, 1);

    edge.step(&peer, &store).await.expect("the pull goes on");

    assert_eq!(edge.status().pending, Pending::AtLeast(1));
}

/// The run that meets the refusal returns it, and the next one pulls what is
/// there and returns. Rejects a run that waits for a sync that cannot come,
/// and one that swallows the refusal.
#[tokio::test]
async fn a_run_over_a_parked_push_drains_the_far_side_and_returns() {
    let peer = ProbePeer::new(MemorySyncPeer::with_limits(FAR, batches_of(1)));
    peer.fail_push.set(Some(FailureClass::Park));
    for at in 1..=4 {
        arrives(&peer, at);
    }
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 1).await;
    let sleep = Recorded::new();
    let mut edge = Edge::new();

    let refused = edge.run(&peer, &store, &mut backoff(), &sleep).await;
    let drained = edge.run(&peer, &store, &mut backoff(), &sleep).await;

    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert!(drained.is_ok(), "{drained:?}");
    assert_eq!(store.snapshot().len(), 5);
    assert_eq!(edge.status().state, EdgeState::PushParked(REFUSED));
    assert_eq!(edge.status().waiting, Waiting::Nothing);
    assert!(sleep.slept.borrow().is_empty());
}

/// A dropped connection on a later pull is waited out, and the push stays
/// parked. Rejects a runner that sets the state to running after a transient
/// failure, and so offers the refused group again, and a run that gives up on
/// the first dropped pull because the edge is not plainly running.
#[tokio::test]
async fn a_transient_pull_does_not_restart_a_parked_push() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    arrives(&peer, 1);
    peer.fail_pull.set(Some(FailureClass::Transient));
    let sleep = Recorded::then(|_| peer.fail_pull.set(None));

    edge.run(&peer, &store, &mut backoff(), &sleep)
        .await
        .expect("the far side comes back");

    assert_eq!(sleep.slept.borrow().len(), 1);
    assert_eq!(store.inner.snapshot().len(), 2);
    assert_eq!(edge.status().state, EdgeState::PushParked(REFUSED));
    assert_eq!(peer.offered.borrow().len(), 1);
}

/// The pull is still held to its own class: an event the local store can never
/// hold parks the whole edge, and a stop stops it. Rejects a runner that lets
/// a parked push hide a later failure.
#[tokio::test]
async fn a_failed_pull_after_a_parked_push_halts_the_whole_edge() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    arrives(&peer, 1);
    store.refuse_ingest.set(Some(StoreLimit::EventDataLen));

    edge.step(&peer, &store)
        .await
        .expect_err("the event cannot land");
    let after = edge.step(&peer, &store).await;

    let cause = Failure::new(Phase::Ingest, FailureClass::Park);
    assert_eq!(edge.status().state, EdgeState::Parked(cause));
    assert!(matches!(after, Err(StepError::Parked(_))), "{after:?}");

    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    peer.fail_pull.set(Some(FailureClass::Stop));

    edge.step(&peer, &store)
        .await
        .expect_err("the far side says stop");

    let cause = Failure::new(Phase::Pull, FailureClass::Stop);
    assert_eq!(
        edge.status().state,
        EdgeState::Stopped(StopCause::Failure(cause))
    );
}

/// A new edge from the same watermark offers the group again, which is how an
/// operator who raised the far side's limit gets it through.
#[tokio::test]
async fn a_rebuilt_edge_offers_the_refused_group_again() {
    let (peer, store, edge) = push_parked(FailureClass::Park).await;
    peer.fail_push.set(None);
    let mut rebuilt = Edge::resuming(edge.status().confirmed, edge.resume_token().copied());

    let stepped = rebuilt
        .step(&peer, &store)
        .await
        .expect("the limit was raised");

    assert_eq!(stepped.pushed, 1);
    assert_eq!(rebuilt.status().state, EdgeState::Running);
}
