//! An oversized group the edge pulled is not offered back (#565, SY-41).
//!
//! The far side is a `StoreSyncPeer`, which refuses a push over its declared
//! event count; `MemorySyncPeer` refuses on bytes alone, so it would take the
//! echo and prove nothing. The far store's own writer is not held to the
//! peer's limits, which is how an oversized group gets onto its log.

use core::cell::Cell;
use core::time::Duration;

use happenstance_core::{Event, EventStore, SequencePosition};
use happenstance_sync::runner::{Adjudicate, Backoff, Edge, EdgeState, Phase, StepError};
use happenstance_sync::{
    Ack, EventGroup, FailureClass, MemoryIngestStore, PeerLimits, Pulled, PushBatch, StoreResume,
    StoreSyncPeer, SyncPeer,
};

use super::probe::{Recorded, Shared};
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

/// A backoff no test here spends: every step succeeds or the edge halts.
fn backoff() -> Backoff {
    Backoff::new(Duration::from_millis(100), Duration::from_secs(30), 0x5EED)
        .expect("the base is below the cap")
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

/// One `run` reads all the way back to the echo. The far side here never
/// counts what waits, so every page of the way is quiet: nothing pushed,
/// nothing new ingested.
///
/// Rejects a run that takes the first such page for the end while it holds
/// back an oversized group it does not recognise. A caller that builds an edge
/// per wake then never gets past page one, and what lies behind the group is
/// never pushed.
#[tokio::test]
async fn one_run_reads_back_to_the_echo_it_is_holding_and_pushes_past_it() {
    const SMALL: usize = 4;
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    for _ in 0..SMALL {
        append(&hub.0, LIMIT).await;
    }
    append(&hub.0, LIMIT + 1).await;
    sync(&mut Edge::new(), &far, &local).await;
    append(&local, 1).await;
    // The first event of the last small group: everything below the oversized
    // one is confirmed.
    let confirmed = local
        .snapshot()
        .get((SMALL - 1) * LIMIT)
        .map(|row| row.position);

    let mut rebuilt = Edge::resuming(confirmed, None);
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("a run");

    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
    assert_eq!(hub.0.snapshot().len(), SMALL * LIMIT + LIMIT + 2);
}

/// Once the group is recognised and the push goes out, a quiet page ends the
/// run again. Rejects an edge that stays in the holding state after its first
/// deferral, which would read a stuck far side to the cap on every later run.
#[tokio::test]
async fn a_run_ends_on_a_quiet_page_once_nothing_is_held_back() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT).await;
    append(&hub.0, LIMIT + 1).await;
    sync(&mut Edge::new(), &far, &local).await;
    let confirmed = local.snapshot().first().map(|row| row.position);
    let mut edge = Edge::resuming(confirmed, None);
    edge.step(&far, &local).await.expect("a step that holds");
    assert!(!edge.status().is_synced(), "the group is held back");
    edge.step(&far, &local)
        .await
        .expect("a step that passes it");
    let stuck = Stuck {
        far,
        pulls: Cell::new(0),
    };

    edge.run(&stuck, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("the run ends, quiet");

    assert_eq!(stuck.pulls.get(), 1);
}

/// A far side that answers every pull with the same page, and never says it
/// has reached the end, cannot hold a run that is holding a group back.
///
/// Rejects a run that reads on for as long as it is deferring, which spins.
#[tokio::test]
async fn a_far_side_stuck_on_one_page_cannot_hold_a_run_that_defers() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, 1).await;
    append(&hub.0, LIMIT).await;
    sync(&mut Edge::new(), &far, &local).await;
    append(&local, LIMIT + 1).await;
    let confirmed = local.snapshot().get(1).map(|row| row.position);
    let stuck = Stuck {
        far,
        pulls: Cell::new(0),
    };

    let mut edge = Edge::resuming(confirmed, None);
    edge.run(&stuck, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("the run ends, quiet");

    assert_eq!(edge.status().state, EdgeState::Running);
    assert!(stuck.pulls.get() > 1, "it read on at least once");
}

/// An edge rebuilt from a watermark and no token reads the far log from the
/// start, and the event it lacks is behind several pages it already holds. This
/// far side answers `Waiting::Unknown` on each, so no count falls. The edge is
/// built afresh each time, as it is on a runtime that evicts it (#636).
///
/// Rejects a run that takes the first such page for the end: it pulls page one
/// on every rebuild, answers `Ok`, and the event never arrives.
#[tokio::test]
async fn a_rebuilt_edge_reads_past_pages_it_holds_when_no_count_is_stated() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    for _ in 0..4 {
        append(&hub.0, LIMIT).await;
    }
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    let confirmed = first.status().confirmed;
    append(&hub.0, 1).await;

    let mut rebuilt = Edge::resuming(confirmed, None);
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("a run");

    assert_eq!(local.snapshot().len(), 4 * LIMIT + 1);
    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
}

/// The same, for an edge resumed with a token that is behind what the local
/// store holds: the process stopped after it landed some pages and before it
/// saved the new token.
///
/// An edge that pushed every echo back moved something on each page. One that
/// passes over them moves nothing (#603).
///
/// Rejects a run that reads on past quiet pages only when it began with no
/// token.
#[tokio::test]
async fn an_edge_resumed_with_a_late_token_reads_past_pages_it_holds() {
    for held in [1, 3] {
        let (far, hub) = far();
        let local = MemoryIngestStore::with_store_id(LOCAL);
        let mut first = Edge::new();
        append(&hub.0, 1).await;
        sync(&mut first, &far, &local).await;
        let token = first.resume_token().copied();
        let confirmed = first.status().confirmed;
        for _ in 0..held {
            append(&hub.0, LIMIT).await;
        }
        sync(&mut first, &far, &local).await;
        append(&hub.0, 1).await;

        let mut resumed = Edge::resuming(confirmed, token);
        resumed
            .run(&far, &local, &mut backoff(), &Recorded::new())
            .await
            .expect("a run");

        assert_eq!(local.snapshot().len(), held * LIMIT + 2, "{held} held");
        assert!(resumed.status().is_synced(), "{:?}", resumed.status());
    }
}

/// The same read against a far side that answers one page for ever ends too.
///
/// Rejects a run that reads on for as long as it has not reached the end.
#[tokio::test]
async fn a_far_side_stuck_on_one_page_cannot_hold_a_rebuilt_edge() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT).await;
    append(&hub.0, LIMIT).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    let stuck = Stuck {
        far,
        pulls: Cell::new(0),
    };

    let mut rebuilt = Edge::resuming(first.status().confirmed, None);
    rebuilt
        .run(&stuck, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("the run ends, quiet");

    assert_eq!(rebuilt.status().state, EdgeState::Running);
    assert!(stuck.pulls.get() > 1, "it read on at least once");
}

/// A far side whose token never moves: every pull starts from the beginning.
struct Stuck {
    far: Far,
    pulls: Cell<usize>,
}

impl SyncPeer for Stuck {
    type Error = <Far as SyncPeer>::Error;
    type Resume = StoreResume;

    async fn pull(&self, _from: Option<&StoreResume>) -> Result<Pulled<StoreResume>, Self::Error> {
        self.pulls.set(self.pulls.get() + 1);
        // Nothing here yields, so an uncapped run would hang without this.
        assert!(self.pulls.get() <= 4_096, "the run reads on without a cap");
        SyncPeer::pull(&self.far, None).await
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        SyncPeer::push(&self.far, batch).await
    }

    fn limits(&self) -> PeerLimits {
        SyncPeer::limits(&self.far)
    }
}

/// A merge rule that answers every group with one event of its own.
struct AlwaysCompensates;

impl Adjudicate for AlwaysCompensates {
    type Error = core::convert::Infallible;

    async fn compensation(
        &self,
        _group: &EventGroup,
        _earlier: &[EventGroup],
    ) -> Result<Vec<Event>, Self::Error> {
        Ok(vec![event(b"compensation")])
    }
}

/// An oversized group that landed with a local compensation is not an echo:
/// the far side has never seen the compensation, so the group is offered,
/// refused and parks where an operator can see it. Rejects a runner that
/// recognises the group by the events it pulled and drops the compensation in
/// silence.
#[tokio::test]
async fn an_oversized_group_that_gained_a_compensation_is_offered_and_parks() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT + 1).await;
    let mut edge = Edge::new().with_adjudicator(AlwaysCompensates);

    let mut outcome = Ok(());
    for _ in 0..MAX_STEPS {
        outcome = edge.step(&far, &local).await.map(drop);
        if outcome.is_err() {
            break;
        }
    }

    assert!(matches!(outcome, Err(StepError::Push(_))), "{outcome:?}");
    assert_eq!(edge.status().confirmed, None);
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
