//! Three frozen promises no peer adapter can break alone, each shown working
//! over the shipped runner (#535).
//!
//! SY-9 and SY-26 forbid shapes of the *contract*: a role on the port, a
//! parent field on the event. Neither shape can be written against this port,
//! so no wrong adapter exists to fail a conformance rule, and an ordinary test
//! holds the half that can be run. SY-13's wrong implementation is a *server*:
//! its input is a request whose tags are out of order, which only raw bytes can
//! hold, because `Tags` sorts itself on the way into memory.

use std::cell::Cell;
use std::collections::BTreeSet;

use happenstance_core::{
    Event, EventId, EventStore, Query, QueryItem, ReadOptions, RecordedAt, SequencePosition,
    SequencedEvent, StoreId, Tag, Tags, collect,
};
use happenstance_sync::runner::Edge;
use happenstance_sync::wire::{Envelope, Route};
use happenstance_sync::{
    Ack, EventGroup, PeerLimits, Pulled, PushBatch, ReplicatedEvent, StoreSyncPeer, SyncPeer,
    serve_sync,
};

use super::probe::Shared;

const TABLET: StoreId = StoreId::from_bytes([0x11; 16]);
const VESSEL: StoreId = StoreId::from_bytes([0x22; 16]);
const DEPOT: StoreId = StoreId::from_bytes([0x33; 16]);

/// Bytes that parse as no codec, so a passing test read no payload (SY-35).
const UNDECODABLE: &[u8] = b"\xFF\xFE\x00\xC3\x28";

/// A store another store's edge steps against.
type Served = StoreSyncPeer<Shared, Shared>;

fn served(store: &Shared) -> Served {
    StoreSyncPeer::new(store.clone(), store.clone())
}

fn ids(store: &Shared) -> BTreeSet<EventId> {
    store.0.snapshot().iter().map(|event| event.id).collect()
}

/// Appends one event and answers it as the store recorded it.
async fn record(store: &Shared, event_type: &'static str, tags: Tags) -> SequencedEvent {
    let event = Event::new(event_type, UNDECODABLE)
        .expect("a valid event")
        .with_tags(tags);
    let position = store.0.append(&[event], None).await.expect("appends");
    store
        .0
        .snapshot()
        .into_iter()
        .find(|held| held.position == position)
        .expect("the store holds what it just appended")
}

/// How many exchanges are running, and the most that ever were at one moment.
#[derive(Default)]
struct Running {
    now: Cell<usize>,
    most: Cell<usize>,
}

impl Running {
    /// Counts `exchange` as running from its first poll to its end, and gives
    /// way once in between. The in-memory stores never do, so without this two
    /// joined steps would run one after the other.
    async fn during<T>(&self, exchange: impl Future<Output = T>) -> T {
        self.now.set(self.now.get() + 1);
        self.most.set(self.most.get().max(self.now.get()));
        tokio::task::yield_now().await;
        let answer = exchange.await;
        self.now.set(self.now.get() - 1);
        answer
    }
}

/// A served store whose exchanges are counted while they run.
struct Counted<'a> {
    inner: Served,
    running: &'a Running,
}

impl SyncPeer for Counted<'_> {
    type Error = <Served as SyncPeer>::Error;
    type Resume = <Served as SyncPeer>::Resume;

    async fn pull(&self, from: Option<&Self::Resume>) -> Result<Pulled<Self::Resume>, Self::Error> {
        self.running.during(self.inner.pull(from)).await
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        self.running.during(self.inner.push(batch)).await
    }

    fn limits(&self) -> PeerLimits {
        self.inner.limits()
    }
}

/// SY-9: one store is a hub to the tablet below it and a spoke to the depot
/// above it, in the same moment, with one type and no role given anywhere.
///
/// The two steps are joined, and `Running` proves that their exchanges
/// overlapped. The second pair carries what the first one brought to the vessel.
#[tokio::test]
async fn one_adapter_serves_both_roles() {
    let (tablet, vessel, depot) = (Shared::new(TABLET), Shared::new(VESSEL), Shared::new(DEPOT));
    for (store, event_type) in [
        (&tablet, "Fitted"),
        (&vessel, "Issued"),
        (&depot, "Shipped"),
    ] {
        record(store, event_type, Tags::empty()).await;
    }

    let running = Running::default();
    let counted = |store| Counted {
        inner: served(store),
        running: &running,
    };
    let (hub, shore) = (counted(&vessel), counted(&depot));
    let (mut below, mut above) = (Edge::new(), Edge::new());
    for _ in 0..2 {
        let (as_hub, as_spoke) =
            tokio::join!(below.step(&hub, &tablet), above.step(&shore, &vessel));
        as_hub.expect("the tablet's exchange with the vessel completes");
        as_spoke.expect("the vessel's exchange with the depot completes");
    }

    assert_eq!(running.most.get(), 2, "both roles, in the same moment");
    let everything = ids(&vessel);
    assert_eq!(everything.len(), 3, "the vessel met both neighbours");
    assert_eq!(ids(&tablet), everything, "the tablet, through its hub");
    assert_eq!(ids(&depot), everything, "the depot, through its spoke");
}

/// SY-26: a domain that needs a causal parent has one, as a tag. It is written
/// on the tablet, relayed by the vessel, and read back at all three stores by
/// a query, with no payload decoded.
#[tokio::test]
async fn causality_is_expressible_without_a_contract_change() {
    let (tablet, vessel, depot) = (Shared::new(TABLET), Shared::new(VESSEL), Shared::new(DEPOT));
    let fault = record(&tablet, "FaultReported", Tags::empty()).await;
    let caused_by = Tag::new(format!("parent:{}", fault.id)).expect("an identity fits in a tag");
    let because: Tags = [caused_by].into_iter().collect();
    let repair = record(&tablet, "PartReplaced", because.clone()).await;
    // At another position in each log, so an edge read off a position is wrong
    // at two of the three.
    record(&vessel, "Issued", Tags::empty()).await;
    record(&depot, "Shipped", Tags::empty()).await;

    let (mut below, mut above) = (Edge::new(), Edge::new());
    below
        .step(&served(&vessel), &tablet)
        .await
        .expect("tablet to vessel");
    above
        .step(&served(&depot), &vessel)
        .await
        .expect("vessel to depot");

    let effects = Query::from_item(QueryItem::tagged(because).expect("one tag"));
    for (place, store) in [("tablet", &tablet), ("vessel", &vessel), ("depot", &depot)] {
        let found = collect(store.0.read(&effects, ReadOptions::new()))
            .await
            .expect("reads");
        let found: Vec<EventId> = found.iter().map(|event| event.id).collect();
        assert_eq!(found, [repair.id], "what the fault caused, at the {place}");

        let parent = store
            .0
            .snapshot()
            .into_iter()
            .find(|event| event.id == repair.id)
            .and_then(|event| {
                let named: Vec<String> =
                    event.tags().values_of("parent").map(String::from).collect();
                named.into_iter().next()
            })
            .expect("the repair names its parent");
        assert!(
            store
                .0
                .snapshot()
                .iter()
                .any(|event| event.id.to_string() == parent),
            "and the {place} holds the event it names"
        );
    }
}

/// The first of two tags in sorted order and the second, of one length, so
/// swapping their bytes leaves a well-formed request.
const FIRST_TAG: &str = "item:aaaa";
const SECOND_TAG: &str = "item:bbbb";

/// A push of one event carrying both tags, as this build encodes it.
fn canonical_push() -> Vec<u8> {
    let tags = [FIRST_TAG, SECOND_TAG]
        .into_iter()
        .map(Tag::from_static)
        .collect();
    let event = Event::new("Counted", UNDECODABLE)
        .expect("a valid event")
        .with_tags(tags);
    let batch = PushBatch::new(vec![EventGroup::new(
        None,
        vec![ReplicatedEvent::new(
            EventId::new(TABLET, SequencePosition::FIRST),
            RecordedAt::from_millis(1_800_000_000_000),
            event,
        )],
    )]);
    postcard::to_stdvec(&Envelope::new(&batch)).expect("encodes")
}

/// The same push from a peer that writes its tags in another order.
fn reordered(canonical: &[u8]) -> Vec<u8> {
    let at = |tag: &str| {
        canonical
            .windows(tag.len())
            .position(|window| window == tag.as_bytes())
            .expect("the request carries the tag")
    };
    let (first, second) = (at(FIRST_TAG), at(SECOND_TAG));
    assert!(first < second, "this build sends its tags sorted");
    let mut swapped = canonical.to_vec();
    swapped[first..first + FIRST_TAG.len()].copy_from_slice(SECOND_TAG.as_bytes());
    swapped[second..second + SECOND_TAG.len()].copy_from_slice(FIRST_TAG.as_bytes());
    swapped
}

fn acked(reply: &[u8]) -> (u64, u64) {
    let ack: Envelope<Ack> = postcard::from_bytes(reply).expect("an ack");
    let ack = ack.into_message();
    (ack.appended, ack.skipped)
}

/// SY-13: one event sent twice, its tags in two orders, is one event. The
/// server takes its identity from the message and never from the bytes.
#[tokio::test]
async fn identity_survives_a_tag_reordering_peer() {
    let depot = Shared::new(DEPOT);
    let server = served(&depot);
    let first = canonical_push();
    let again = reordered(&first);
    assert_ne!(first, again, "the two requests differ on the wire");

    let landed = serve_sync(&server, Route::Push, &first).await;
    assert_eq!(acked(&landed.expect("lands")), (1, 0));
    let repeated = serve_sync(&server, Route::Push, &again).await;
    assert_eq!(acked(&repeated.expect("is answered")), (0, 1));
    assert_eq!(depot.0.snapshot().len(), 1);
}

/// SY-13's wrong server: content-addressed identity, over the bytes received.
struct HashesTheRequest {
    store: Served,
}

impl HashesTheRequest {
    async fn push(&self, request: &[u8]) -> (u64, u64) {
        // The bytes stand for their own digest: what matters is that two
        // requests with different bytes name two events.
        let digest = request.iter().fold(0_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let mut origin = [0_u8; 16];
        origin[..8].copy_from_slice(&digest.to_be_bytes());
        let batch: Envelope<PushBatch> = postcard::from_bytes(request).expect("a push");
        let mut batch = batch.into_message();
        for event in batch.groups.iter_mut().flat_map(|group| &mut group.events) {
            event.id = EventId::new(StoreId::from_bytes(origin), SequencePosition::FIRST);
        }
        let ack = self.store.push(&batch).await.expect("lands");
        (ack.appended, ack.skipped)
    }
}

/// The check above can fail: the hashing server skips a repeat of the same
/// bytes, and takes the reordered request for a second event.
#[tokio::test]
async fn a_server_that_hashes_the_request_takes_one_event_for_two() {
    let depot = Shared::new(DEPOT);
    let server = HashesTheRequest {
        store: served(&depot),
    };
    let first = canonical_push();
    assert_eq!(server.push(&first).await, (1, 0));
    assert_eq!(
        server.push(&first).await,
        (0, 1),
        "right until a peer differs"
    );
    assert_eq!(server.push(&reordered(&first)).await, (1, 0));
    assert_eq!(depot.0.snapshot().len(), 2, "one event, held twice");
}
