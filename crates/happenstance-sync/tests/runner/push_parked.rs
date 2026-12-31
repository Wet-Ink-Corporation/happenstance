//! A push that can never land parks the push alone, and the edge goes on
//! pulling (#454).
//!
//! The far side here refuses every push for good. What another store wrote
//! still has to arrive, so each test seeds the far side after the refusal and
//! looks for it in the local log.

use core::cell::{Cell, RefCell};
use core::num::NonZeroU32;
use core::time::Duration;
use std::collections::BTreeSet;

use happenstance_core::{EventId, StoreLimit};
use happenstance_sync::runner::{
    Backoff, Edge, EdgeState, Failure, Pending, Phase, RetentionGap, StepError, StopCause,
};
use happenstance_sync::{
    Ack, EventGroup, FailureClass, MemoryIngestStore, MemoryResume, MemorySyncPeer, PeerLimits,
    Pulled, PushBatch, SendSyncPeer, SyncPeer, Waiting,
};

use super::probe::{ProbePeer, ProbePeerError, ProbeStore, Recorded};
use super::{FAR, LOCAL, ORIGIN, append_local, append_sized, batches_of, foreign};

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

/// The run that meets the refusal pulls what is there and then returns it, and
/// the next one returns `Ok`. Rejects a run that waits for a sync that cannot
/// come, one that swallows the refusal, and one that returns it with pages
/// still to read: an application that builds an edge per sync would read page
/// one again each time and never receive the rest.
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
    let received = store.snapshot().len();
    let offers = peer.offered.borrow().len();
    let again = edge.run(&peer, &store, &mut backoff(), &sleep).await;

    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert_eq!(received, 5, "one written here, four pulled");
    assert_eq!(offers, 2, "when it was met, and once more at the end");
    assert!(again.is_ok(), "{again:?}");
    assert_eq!(peer.offered.borrow().len(), 2, "a later run offers nothing");
    assert_eq!(edge.status().state, EdgeState::PushParked(REFUSED));
    assert_eq!(edge.status().waiting, Waiting::Nothing);
    assert!(sleep.slept.borrow().is_empty());
}

/// The far side goes away after it refused the write and before the rest is
/// pulled, for longer than the run waits. The refusal is still owed, so the
/// next run on the edge pulls the rest and returns it.
///
/// Rejects a run that keeps what it owes only for as long as it lasts: the
/// refusal is then never returned, and every later run answers `Ok` over a
/// write that is stuck.
#[tokio::test]
async fn a_refusal_a_run_could_not_report_is_returned_by_the_next() {
    let probe = ProbePeer::new(MemorySyncPeer::with_limits(FAR, batches_of(1)));
    probe.fail_push.set(Some(FailureClass::Park));
    for at in 1..=3 {
        arrives(&probe, at);
    }
    let peer = AwayAfterItsFirstPull {
        probe,
        away: Cell::new(false),
    };
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 1).await;
    let sleep = Recorded::new();
    let mut edge = Edge::new();

    let away = edge.run(&peer, &store, &mut backoff(), &sleep).await;
    let received = store.snapshot().len();
    let refused = edge.run(&peer.probe, &store, &mut backoff(), &sleep).await;
    let again = edge.run(&peer.probe, &store, &mut backoff(), &sleep).await;

    assert!(matches!(away, Err(StepError::Pull(_))), "{away:?}");
    assert_eq!(received, 2, "one written here, one pulled");
    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert_eq!(store.snapshot().len(), 4, "the rest arrived first");
    assert!(again.is_ok(), "{again:?}");
    assert_eq!(peer.probe.offered.borrow().len(), 2);
}

/// Each run on one edge pulls what is there before it returns a refusal, also
/// when an earlier run's second offer was taken.
///
/// Rejects an edge that stays at its second offer after that run: the next
/// refusal ends the run at once, with pages unread.
#[tokio::test]
async fn a_later_refusal_is_put_off_like_the_first() {
    let peer = RefusesEachWriteOnce {
        probe: ProbePeer::new(MemorySyncPeer::with_limits(FAR, batches_of(1))),
        met: RefCell::new(BTreeSet::new()),
    };
    let store = MemoryIngestStore::with_store_id(LOCAL);
    let mut edge = Edge::new();

    for round in 0..2 {
        append_local(&store, 1).await;
        for at in 1..=3 {
            arrives(&peer.probe, 3 * round + at);
        }

        edge.run(&peer, &store, &mut backoff(), &Recorded::new())
            .await
            .expect("the second offer is taken");

        assert!(edge.status().is_synced(), "{:?}", edge.status());
    }
    assert_eq!(store.snapshot().len(), 8);
    assert_eq!(peer.met.borrow().len(), 2, "each write was refused once");
}

/// A far side that refuses a write of the local store the first time it is
/// offered, for good as far as its answer says, and takes it the second.
struct RefusesEachWriteOnce {
    probe: ProbePeer,
    met: RefCell<BTreeSet<EventId>>,
}

impl SyncPeer for RefusesEachWriteOnce {
    type Error = ProbePeerError;
    type Resume = MemoryResume;

    async fn pull(&self, from: Option<&MemoryResume>) -> Result<Pulled<MemoryResume>, Self::Error> {
        SyncPeer::pull(&self.probe, from).await
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        let mut written_here = batch.events().filter(|event| event.id.store() == LOCAL);
        if written_here.any(|event| self.met.borrow_mut().insert(event.id)) {
            return Err(ProbePeerError::Injected(FailureClass::Park));
        }
        SyncPeer::push(&self.probe, batch).await
    }

    fn limits(&self) -> PeerLimits {
        SyncPeer::limits(&self.probe)
    }
}

/// A far side that answers one pull and then drops every later one.
struct AwayAfterItsFirstPull {
    probe: ProbePeer,
    away: Cell<bool>,
}

impl SyncPeer for AwayAfterItsFirstPull {
    type Error = ProbePeerError;
    type Resume = MemoryResume;

    async fn pull(&self, from: Option<&MemoryResume>) -> Result<Pulled<MemoryResume>, Self::Error> {
        if self.away.replace(true) {
            return Err(ProbePeerError::Injected(FailureClass::Transient));
        }
        SyncPeer::pull(&self.probe, from).await
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        SyncPeer::push(&self.probe, batch).await
    }

    fn limits(&self) -> PeerLimits {
        SyncPeer::limits(&self.probe)
    }
}

/// Good writes ahead of the one the far side can never take still reach it.
/// Rejects a runner that parks on a refused batch of several groups: nothing
/// in it lands, and an operator who looks at the first finds a good write.
#[tokio::test]
async fn good_writes_ahead_of_the_refused_one_still_land() {
    let peer = Picky {
        inner: MemorySyncPeer::new(FAR),
    };
    let store = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&store, 5).await;
    append_sized(&store, &[TOO_LARGE]).await;
    append_local(&store, 1).await;
    let mut edge = Edge::new();

    let refused = edge
        .run(&peer, &store, &mut backoff(), &Recorded::new())
        .await;

    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert_eq!(edge.status().state, EdgeState::PushParked(REFUSED));
    let fifth = store.snapshot().get(4).map(|row| row.position);
    assert_eq!(edge.status().confirmed, fifth, "the bad one is next");
}

/// The bytes of a payload [`Picky`] refuses, and declares nothing about.
const TOO_LARGE: usize = 64;

/// A far side whose store refuses a large event that its declared limits
/// allow, as a store with a tag or row ceiling of its own does.
struct Picky {
    inner: MemorySyncPeer,
}

impl SyncPeer for Picky {
    type Error = ProbePeerError;
    type Resume = MemoryResume;

    async fn pull(&self, from: Option<&MemoryResume>) -> Result<Pulled<MemoryResume>, Self::Error> {
        Ok(SendSyncPeer::pull(&self.inner, from).await?)
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        if batch.events().any(|event| event.payload_len() >= TOO_LARGE) {
            return Err(ProbePeerError::Injected(FailureClass::Park));
        }
        Ok(SendSyncPeer::push(&self.inner, batch).await?)
    }

    fn limits(&self) -> PeerLimits {
        SendSyncPeer::limits(&self.inner)
    }
}

/// An answer from another store stops the edge although its push is parked.
/// Rejects a runner whose parked state skips the incarnation check.
#[tokio::test]
async fn another_store_answering_stops_an_edge_with_a_parked_push() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    peer.answer_as(Some(FAR));
    edge.step(&peer, &store).await.expect("this pins the store");
    peer.answer_as(Some(ORIGIN));

    let changed = edge.step(&peer, &store).await;

    assert!(
        matches!(changed, Err(StepError::Incarnation(_))),
        "{changed:?}"
    );
    assert!(matches!(
        edge.status().state,
        EdgeState::Stopped(StopCause::Incarnation(_))
    ));
}

/// A pull refused as a gap stops the edge although its push is parked.
/// Rejects a runner that keeps pulling past removed history in silence.
#[tokio::test]
async fn a_gap_stops_an_edge_with_a_parked_push() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    peer.fail_pull.set(Some(FailureClass::Reseed));

    edge.step(&peer, &store)
        .await
        .expect_err("the history is gone");

    assert_eq!(
        edge.status().retention_gap(),
        Some(RetentionGap::new(Phase::Pull, None))
    );
}

/// A far side that never says it has nothing more cannot hold a run whose push
/// is parked. Rejects a run that reads on until it is synced, which is never.
#[tokio::test]
async fn a_far_side_that_never_counts_cannot_hold_a_run_with_a_parked_push() {
    let (peer, store, mut edge) = push_parked(FailureClass::Park).await;
    arrives(&peer, 1);
    peer.stuck_waiting.set(Some(Waiting::Unknown));

    edge.run(&peer, &store, &mut backoff(), &Recorded::new())
        .await
        .expect("the run ends, quiet");

    assert_eq!(store.inner.snapshot().len(), 2);
    assert_eq!(edge.status().state, EdgeState::PushParked(REFUSED));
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
