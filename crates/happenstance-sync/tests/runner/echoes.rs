//! An oversized group the edge pulled is not offered back (#565, SY-41).
//!
//! The far side is a `StoreSyncPeer`, which refuses a push over its declared
//! event count; `MemorySyncPeer` refuses on bytes alone, so it would take the
//! echo and prove nothing. The far store's own writer is not held to the
//! peer's limits, which is how an oversized group gets onto its log.

use core::cell::{Cell, RefCell};
use core::time::Duration;

use happenstance_core::{Event, EventStore, MemoryStoreError, SequencePosition};
use happenstance_sync::runner::{Adjudicate, Backoff, Edge, EdgeState, Phase, StepError};
use happenstance_sync::wire::{ResumeToken, Route};
use happenstance_sync::write_group::GroupOrderError;
use happenstance_sync::{
    Ack, Classify, EventGroup, Exchange, FailureClass, IngestGroup, IngestStore, MemoryIngestStore,
    PeerLimits, Pulled, PushBatch, RemoteSyncPeer, ServeError, StoreResume, StoreSyncPeer,
    SyncPeer, Waiting, serve_sync,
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
/// side refuses it, the push parks, and nothing written here after it leaves.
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

/// The device died after it landed an oversized group and before its push had
/// passed over it, and kept its token, which is already past that group (#602).
/// So a pull from the token never shows it where the group came from.
///
/// Rejects an edge that takes the end of the log for proof: it hands the group
/// back, central refuses it, the push parks on every restart, and no later
/// local write reaches central.
#[tokio::test]
async fn a_token_past_an_echo_does_not_park_the_edge() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT).await;
    append(&hub.0, LIMIT + 1).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    // The watermark as it was before the push passed the oversized group.
    let confirmed = local.snapshot().first().map(|row| row.position);
    let token = first.resume_token().copied().expect("a pull gave a token");
    append(&local, 1).await;

    let mut rebuilt = Edge::resuming(confirmed, None).with_resume_token(token);
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("nothing is refused");

    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
    assert_eq!(hub.0.snapshot().len(), 2 * LIMIT + 2, "the local write too");
}

/// A run whose push is refused once pulls what is left and offers the write
/// again, and this time it is taken. Meanwhile an oversized group arrived, and
/// a parked push remembers nothing of what arrives (#454). So the edge has to
/// go back and learn that group before it offers it, although its own pulls
/// began at the start.
///
/// Rejects an edge that still counts itself as having read the whole log: it
/// hands the group back, central refuses it, and the push parks for good.
#[tokio::test]
async fn a_push_restarted_in_a_run_hands_back_no_group_that_arrived_meanwhile() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&local, LIMIT).await;
    append(&hub.0, 1).await;
    append(&hub.0, LIMIT + 1).await;
    let peer = RefusesOnce {
        far,
        offered: RefCell::new(Vec::new()),
    };
    let mut edge = Edge::new();

    edge.run(&peer, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("the second offer is taken");

    assert!(edge.status().is_synced(), "{:?}", edge.status());
    assert_eq!(hub.0.snapshot().len(), local.snapshot().len());
    let offered = peer.offered.borrow();
    assert_eq!(offered.get(..2), Some(&[LIMIT, LIMIT][..]), "{offered:?}");
    assert!(offered.iter().all(|events| *events <= LIMIT), "{offered:?}");
}

/// The push is refused for good while the edge is on its way back to the end:
/// it has found the oversized group it was looking for, and offers the write
/// behind it. The edge gives the way back up and keeps its token.
///
/// Rejects an edge that reports a token near the start from then on, which a
/// caller storing it after every step would write over a good one.
#[tokio::test]
async fn a_push_refused_on_the_way_back_leaves_the_token_it_had() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    // As by hand: a step would have pushed the write before the next page.
    let mut token = None;
    for count in [LIMIT + 1, LIMIT, LIMIT] {
        append(&hub.0, count).await;
        let pulled = far.pull(token.as_ref()).await.expect("a pull");
        let groups: Vec<_> = pulled
            .batch
            .groups
            .iter()
            .map(|group| IngestGroup::new(&group.events, &[]))
            .collect();
        IngestStore::ingest(&local, &groups)
            .await
            .expect("an in-memory ingest");
        if token.is_none() {
            append(&local, 1).await;
        }
        token = Some(pulled.resume);
    }
    let token = token.expect("a pull gave a token");
    let peer = RefusesOnce {
        far,
        offered: RefCell::new(Vec::new()),
    };
    let mut edge = Edge::new().with_resume_token(token);

    edge.step(&peer, &local).await.expect("it goes back");
    let refused = edge.step(&peer, &local).await;

    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert_eq!(edge.resume_token(), Some(&token));
    edge.step(&peer, &local).await.expect("the pull goes on");
    assert_eq!(edge.resume_token(), Some(&token), "from where it was");
}

/// A far side that refuses the first push it is offered for good and takes
/// every later one its limits allow, as one an operator repairs meanwhile does.
struct RefusesOnce {
    far: Far,
    /// The number of events in each push offered.
    offered: RefCell<Vec<usize>>,
}

#[derive(Debug, thiserror::Error)]
enum RefusesOnceError {
    #[error("refused, this once")]
    Refused,
    #[error(transparent)]
    Far(<Far as SyncPeer>::Error),
}

impl Classify for RefusesOnceError {
    fn class(&self) -> FailureClass {
        match self {
            Self::Refused => FailureClass::Park,
            Self::Far(error) => error.class(),
        }
    }
}

impl SyncPeer for RefusesOnce {
    type Error = RefusesOnceError;
    type Resume = StoreResume;

    async fn pull(&self, from: Option<&StoreResume>) -> Result<Pulled<StoreResume>, Self::Error> {
        SyncPeer::pull(&self.far, from)
            .await
            .map_err(RefusesOnceError::Far)
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        let before = {
            let mut offered = self.offered.borrow_mut();
            offered.push(batch.events().count());
            offered.len()
        };
        if before == 1 {
            return Err(RefusesOnceError::Refused);
        }
        SyncPeer::push(&self.far, batch)
            .await
            .map_err(RefusesOnceError::Far)
    }

    fn limits(&self) -> PeerLimits {
        SyncPeer::limits(&self.far)
    }
}

/// An oversized group that arrived while the push was parked is recognised by
/// an edge built from the token and watermark the parked one kept, once the
/// limit is raised for the write that was stuck (#454, #602). That token is
/// past the group.
///
/// Rejects an edge that hands the group back, so raising the limit for one
/// write leaves the push stuck behind another.
#[tokio::test]
async fn an_edge_rebuilt_after_a_parked_push_recognises_what_arrived_meanwhile() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&local, LIMIT + 1).await;
    append(&hub.0, 1).await;
    append(&hub.0, LIMIT + 2).await;
    let mut parked = Edge::new();
    let refused = parked
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await;
    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    append(&local, 1).await;
    let token = parked.resume_token().copied().expect("a pull gave a token");
    let raised = StoreSyncPeer::with_limits(hub.clone(), hub.clone(), batches_of(LIMIT + 1));

    let mut rebuilt = Edge::resuming(parked.status().confirmed, None).with_resume_token(token);
    sync(&mut rebuilt, &raised, &local).await;

    assert_eq!(rebuilt.status().last_failure, None);
    assert_eq!(hub.0.snapshot().len(), local.snapshot().len());
}

/// The same restart with ordinary echoes and local writes mixed in behind the
/// oversized group. On the way back the edge meets every one of its own writes
/// between groups the far side sent, and passes over only the latter (#603).
/// What the far side sends after that is not handed back.
///
/// Rejects an edge that, once it has gone back, takes what it meets on the way
/// for the far side's own and moves the watermark past a write that never
/// arrived.
#[tokio::test]
async fn an_edge_that_went_back_withholds_no_local_write() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    // A device whose pulls landed and whose pushes never left, as by hand: a
    // step would have pushed each local write before the next.
    let mut token = None;
    for count in [LIMIT + 1, LIMIT, LIMIT, LIMIT] {
        append(&hub.0, count).await;
        let pulled = far.pull(token.as_ref()).await.expect("a pull");
        let groups: Vec<_> = pulled
            .batch
            .groups
            .iter()
            .map(|group| IngestGroup::new(&group.events, &[]))
            .collect();
        IngestStore::ingest(&local, &groups)
            .await
            .expect("an in-memory ingest");
        token = Some(pulled.resume);
        append(&local, 1).await;
    }
    assert_eq!(hub.0.snapshot().len(), 4 * LIMIT + 1, "nothing pushed yet");

    let mut rebuilt = Edge::new().with_resume_token(token.expect("a pull gave a token"));
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("nothing is refused");

    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
    let held = 4 * LIMIT + 1 + 4;
    assert_eq!(hub.0.snapshot().len(), held, "every local write arrived");
    assert_eq!(local.snapshot().len(), held);

    append(&hub.0, LIMIT).await;
    let stepped = rebuilt.step(&far, &local).await.expect("a step");
    assert_eq!(stepped.pushed, 0, "a new echo is passed over");
    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
}

/// The edge that went back finds the group early, with pages behind it that the
/// device already holds and that this far side does not count. The device wrote
/// those itself, so the group is the last thing in its own log and nothing is
/// left to push: every page after it is quiet.
///
/// Rejects an edge that treats only its first way to the end as a first read.
/// Its run answers `Ok` part of the way, and each later run moves one page
/// (#636).
#[tokio::test]
async fn an_edge_that_went_back_reads_to_the_end_in_the_same_run() {
    const SMALL: usize = 6;
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    for _ in 0..SMALL {
        append(&local, LIMIT).await;
    }
    append(&hub.0, LIMIT + 1).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    // The last small group is confirmed and the oversized one is not.
    let confirmed = local
        .snapshot()
        .get((SMALL - 1) * LIMIT)
        .map(|row| row.position);
    let token = first.resume_token().copied().expect("a pull gave a token");

    let mut rebuilt = Edge::resuming(confirmed, None).with_resume_token(token);
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("nothing is refused");

    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
}

/// A caller may store `resume_token()` after any step, also while the edge
/// reads from the start again: until it is back at the end, the answer is the
/// token it had.
///
/// Rejects an edge that reports nothing there, which a caller storing the
/// `Option` writes over a good token, and one that reports a token near the
/// start. It also may not say that nothing waits, with the whole log to read.
#[tokio::test]
async fn an_edge_that_went_back_still_reports_the_token_it_had() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    for _ in 0..3 {
        append(&hub.0, LIMIT).await;
    }
    append(&hub.0, LIMIT + 1).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    let confirmed = local.snapshot().get(2 * LIMIT).map(|row| row.position);
    let token = first.resume_token().copied().expect("a pull gave a token");

    let mut rebuilt = Edge::resuming(confirmed, None).with_resume_token(token);
    rebuilt.step(&far, &local).await.expect("it goes back");
    assert_eq!(rebuilt.resume_token(), Some(&token));
    assert_eq!(rebuilt.status().waiting, Waiting::Unknown);
    rebuilt.step(&far, &local).await.expect("a first page");
    assert_eq!(rebuilt.resume_token(), Some(&token));

    sync(&mut rebuilt, &far, &local).await;
    assert_eq!(rebuilt.resume_token(), Some(&token), "the end again");
    append(&hub.0, 1).await;
    sync(&mut rebuilt, &far, &local).await;
    assert_ne!(rebuilt.resume_token(), Some(&token), "and on from there");
}

/// The same restart against a far side that has since removed its early
/// history. Reading from the start is refused there, and the edge's own token
/// is still good, so the edge goes back to it rather than stopping: the pull
/// was never behind.
///
/// Rejects an edge that stops with a retention gap it does not have. The group
/// cannot be recognised now, so it is offered and refused, as it was before.
#[tokio::test]
async fn an_edge_that_cannot_read_from_the_start_goes_back_to_its_token() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT + 1).await;
    let mut first = Edge::new();
    sync(&mut first, &far, &local).await;
    let token = first.resume_token().copied().expect("a pull gave a token");
    let compacted = Compacted {
        far,
        from_the_start: Cell::new(0),
    };

    let mut rebuilt = Edge::new().with_resume_token(token);
    let refused = rebuilt
        .run(&compacted, &local, &mut backoff(), &Recorded::new())
        .await;

    assert!(matches!(refused, Err(StepError::Push(_))), "{refused:?}");
    assert_eq!(compacted.from_the_start.get(), 1, "it went back, once");
    assert_eq!(rebuilt.status().retention_gap(), None);
    assert_eq!(rebuilt.resume_token(), Some(&token));
}

/// A token the far side refuses stops an edge built with it, and nothing lands
/// (#602). The far side is served over the wire, where a token is text, so this
/// one can be a text it never minted.
///
/// Rejects an edge that answers the refusal by reading from the start on its
/// own: events the far side has removed since would be missed in silence.
#[tokio::test]
async fn a_refused_token_stops_a_restored_edge_and_lands_nothing() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, 1).await;
    let limits = SyncPeer::limits(&far);
    let served = Served {
        far,
        requests: Cell::new(0),
    };
    let peer = RemoteSyncPeer::new(served, limits);
    let mut edge = Edge::new().with_resume_token(ResumeToken::new("another-stores-cursor"));

    let refused = edge.step(&peer, &local).await;
    let again = edge.step(&peer, &local).await;

    assert!(matches!(refused, Err(StepError::Pull(_))), "{refused:?}");
    assert!(matches!(again, Err(StepError::Stopped(_))), "{again:?}");
    assert!(local.snapshot().is_empty(), "nothing landed");
    assert_eq!(peer.exchange().requests.get(), 1, "stopped means no I/O");
}

/// An older token leaves pages the device already holds, and this far side
/// counts nothing. Rejects a run that takes the first of them for the end and
/// answers `Ok` with a new event still behind it (#636).
#[tokio::test]
async fn an_older_token_is_read_through_in_one_run() {
    let (far, hub) = far();
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append(&hub.0, LIMIT).await;
    let mut first = Edge::new();
    first.step(&far, &local).await.expect("a first page");
    let older = first.resume_token().copied().expect("a pull gave a token");
    for _ in 0..3 {
        append(&hub.0, LIMIT).await;
    }
    sync(&mut first, &far, &local).await;
    append(&hub.0, 1).await;

    let mut rebuilt = Edge::resuming(first.status().confirmed, None).with_resume_token(older);
    rebuilt
        .run(&far, &local, &mut backoff(), &Recorded::new())
        .await
        .expect("a run");

    assert_eq!(local.snapshot().len(), 4 * LIMIT + 1);
    assert!(rebuilt.status().is_synced(), "{:?}", rebuilt.status());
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

/// [`Far`] behind its wire messages, counting the requests.
struct Served {
    far: Far,
    requests: Cell<usize>,
}

impl Exchange for Served {
    type Error = ServeError<GroupOrderError, MemoryStoreError>;

    async fn exchange(&self, route: Route, request: Vec<u8>) -> Result<Vec<u8>, Self::Error> {
        self.requests.set(self.requests.get() + 1);
        serve_sync(&self.far, route, &request).await
    }
}

/// A far side that has removed its early history: a pull from the start is
/// refused as `Reseed` and counted, and one from a kept token is answered.
struct Compacted {
    far: Far,
    from_the_start: Cell<usize>,
}

#[derive(Debug, thiserror::Error)]
enum CompactedError {
    #[error("the start of this log is gone")]
    Removed,
    #[error(transparent)]
    Far(<Far as SyncPeer>::Error),
}

impl Classify for CompactedError {
    fn class(&self) -> FailureClass {
        match self {
            Self::Removed => FailureClass::Reseed,
            Self::Far(error) => error.class(),
        }
    }
}

impl SyncPeer for Compacted {
    type Error = CompactedError;
    type Resume = StoreResume;

    async fn pull(&self, from: Option<&StoreResume>) -> Result<Pulled<StoreResume>, Self::Error> {
        if from.is_none() {
            self.from_the_start.set(self.from_the_start.get() + 1);
            return Err(CompactedError::Removed);
        }
        SyncPeer::pull(&self.far, from)
            .await
            .map_err(CompactedError::Far)
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        SyncPeer::push(&self.far, batch)
            .await
            .map_err(CompactedError::Far)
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
/// still offered, alone, and the far side's refusal parks the push where an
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
            EdgeState::PushParked(failure)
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
