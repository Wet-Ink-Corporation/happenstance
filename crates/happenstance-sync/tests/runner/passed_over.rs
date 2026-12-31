//! What the far side sent is not pushed back to it (#603, SY-27, ADR-0130),
//! and nothing the far side lacks is withheld.
//!
//! The groups here are within the far side's limits, so a push of one would be
//! taken and skipped, and a runner that echoes still converges. What tells the
//! two apart is the number of events a step pushed. `echoes.rs` has the groups
//! no push can carry.

use core::convert::Infallible;

use happenstance_core::Event;
use happenstance_sync::runner::{Adjudicate, Edge};
use happenstance_sync::{
    EventGroup, FailureClass, IngestGroup, IngestStore, MemoryIngestStore, MemorySyncPeer, SyncPeer,
};

use super::probe::ProbePeer;
use super::{FAR, LOCAL, ORIGIN, append_local, batches_of, event, foreign, ids};

/// The most steps a test takes before it decides the edge will never sync
/// (H-13).
const MAX_STEPS: usize = 32;

/// Steps until the edge reports synced, and counts the events it pushed.
async fn pushed_until_synced<P, A>(
    edge: &mut Edge<P::Resume, A>,
    far: &P,
    local: &MemoryIngestStore,
) -> usize
where
    P: SyncPeer,
    A: Adjudicate,
{
    let mut pushed = 0;
    for _ in 0..MAX_STEPS {
        let stepped = edge.step(far, local).await.expect("a step");
        pushed += stepped.pushed;
        if edge.status().is_synced() {
            return pushed;
        }
    }
    panic!("not synced in {MAX_STEPS} steps: {:?}", edge.status());
}

/// Puts one event of another store on the far side's log.
fn seed(far: &MemorySyncPeer, at: u64) {
    far.seed(EventGroup::new(None, vec![foreign(ORIGIN, at)]))
        .expect("an unpoisoned peer");
}

/// A new device joins a hub that holds seven events, two to a page, and has
/// one of its own.
///
/// Rejects the runner `0.8.0` shipped, which uploaded the whole log it had just
/// downloaded.
#[tokio::test]
async fn a_new_device_pushes_only_what_it_wrote() {
    let far = MemorySyncPeer::with_limits(FAR, batches_of(2));
    (1..=7).for_each(|at| seed(&far, at));
    let local = MemoryIngestStore::with_store_id(LOCAL);
    append_local(&local, 1).await;
    let mut edge = Edge::new();

    let pushed = pushed_until_synced(&mut edge, &far, &local).await;

    assert_eq!(pushed, 1);
    assert_eq!(local.snapshot().len(), 8);
    assert_eq!(
        edge.status().confirmed,
        local.snapshot().last().map(|row| row.position),
        "the watermark moved past what was passed over"
    );
}

/// The far side minted this event and has lost it, and the local store got it
/// over another edge.
///
/// Rejects a runner that filters by origin: the one event only this edge can
/// give back is the one it withholds.
#[tokio::test]
async fn an_event_the_far_side_minted_and_never_sent_is_offered() {
    let far = MemorySyncPeer::new(FAR);
    let local = MemoryIngestStore::with_store_id(LOCAL);
    let lost = [foreign(FAR, 1)];
    let landed = IngestStore::ingest(&local, &[IngestGroup::new(&lost, &[])])
        .await
        .expect("an in-memory ingest");
    assert_eq!(landed.appended, 1);

    let pushed = pushed_until_synced(&mut Edge::new(), &far, &local).await;

    assert_eq!(pushed, 1);
}

/// Both sides hold a different event under one identity (SY-42), and the far
/// side sent its own.
///
/// Rejects a runner that remembers an identity whatever the ingest said about
/// it: the far side has never seen the local event, and would never be offered
/// it, or report the clash on its own side.
#[tokio::test]
async fn an_event_whose_identity_was_reused_is_offered() {
    let far = MemorySyncPeer::new(FAR);
    seed(&far, 1);
    let local = MemoryIngestStore::with_store_id(LOCAL);
    let mut other = foreign(ORIGIN, 1);
    other.event = event(b"another event under the same identity");
    IngestStore::ingest(&local, &[IngestGroup::new(&[other], &[])])
        .await
        .expect("an in-memory ingest");
    let mut edge = Edge::new();

    let pushed = pushed_until_synced(&mut edge, &far, &local).await;

    assert_eq!(edge.status().diverged.len(), 1, "the clash was found");
    assert_eq!(pushed, 1);
}

/// A merge rule that answers every group with one event of its own.
struct AlwaysCompensates;

impl Adjudicate for AlwaysCompensates {
    type Error = Infallible;

    async fn compensation(
        &self,
        _group: &EventGroup,
        _earlier: &[EventGroup],
    ) -> Result<Vec<Event>, Self::Error> {
        Ok(vec![event(b"compensation")])
    }
}

/// Rejects a runner that passes over a group because its first event was
/// pulled: the compensation that landed with it would never leave this store.
#[tokio::test]
async fn a_group_that_gained_a_compensation_is_pushed_whole() {
    let far = MemorySyncPeer::new(FAR);
    seed(&far, 1);
    let local = MemoryIngestStore::with_store_id(LOCAL);
    let mut edge = Edge::new().with_adjudicator(AlwaysCompensates);

    // One step: the compensation comes back on the next pull, and this rule
    // would answer that too.
    let stepped = edge.step(&far, &local).await.expect("a step");

    assert_eq!(stepped.pushed, 2);
    let held = far.pull(None).await.expect("an in-memory pull");
    assert_eq!(held.batch.events().count(), 2);
}

/// The local log is a pulled event, one written here, and another pulled one.
///
/// Rejects a runner that stops at the second echo, which needs a second step;
/// and one that moves the watermark past it before the push in between is
/// acknowledged, which loses the event written here when that push fails.
#[tokio::test]
async fn echoes_on_both_sides_of_a_local_event_are_passed_with_its_push() {
    let far = ProbePeer::new(MemorySyncPeer::new(FAR));
    let local = MemoryIngestStore::with_store_id(LOCAL);
    let mut edge = Edge::new();
    seed(&far.inner, 1);
    edge.step(&far, &local).await.expect("nothing to push");
    let written_here = append_local(&local, 1).await;
    seed(&far.inner, 2);
    far.fail_push.set(Some(FailureClass::Transient));

    edge.step(&far, &local).await.expect_err("the push fails");
    assert!(edge.status().confirmed.as_ref() < written_here.first());

    far.fail_push.set(None);
    let stepped = edge.step(&far, &local).await.expect("a step");

    assert_eq!(stepped.pushed, 1);
    assert!(edge.status().is_synced(), "{:?}", edge.status());
    assert_eq!(ids(&local.snapshot()).len(), 3);
}
