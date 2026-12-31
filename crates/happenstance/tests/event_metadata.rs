//! Application metadata through the typed layer (#561), and the public encoder
//! that writes what `commit` writes (#492).
//!
//! The wrong implementations these reject: a command that drops the metadata or
//! lets it replace the codec tag; a read that hands back the framing with it, or
//! hides what an event written outside this crate carries; and an encoder whose
//! event a reader holding another codec cannot decode.

#![cfg(all(feature = "memory", feature = "json"))]

use core::convert::Infallible;
use core::num::{NonZeroU32, NonZeroUsize};

use happenstance::bytes::Bytes;
use happenstance::testing::given;
use happenstance::{
    Chunk, Codec, CodecError, CommandError, CommandOutcome, DecisionModel, Delivered, DomainEvent,
    Event, EventStore, EventType, Json, MemoryEventStore, MemoryProjectionBatch,
    MemoryProjectionStore, MemoryProjectionStoreError, Projection, ProjectionId, Query,
    ReadOptions, Retry, SequencedEvent, Tags, collect, commit, commit_with_metadata, encode_event,
    run_projection,
};
use happenstance_testkit::fixtures::MemoryFixture;
use happenstance_testkit::{FaultyStore, Fixture};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Payment {
    Requested { amount: u32 },
    Approved,
}

const REQUESTED: EventType = EventType::from_static("PaymentRequested");
const APPROVED: EventType = EventType::from_static("PaymentApproved");

impl DomainEvent for Payment {
    const EVENT_TYPES: &'static [EventType] = &[REQUESTED, APPROVED];

    fn event_type(&self) -> EventType {
        match self {
            Self::Requested { .. } => REQUESTED,
            Self::Approved => APPROVED,
        }
    }

    fn tags(&self) -> Tags {
        payment_tags()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(
        codec: &C,
        _event_type: &EventType,
        data: &Bytes,
    ) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

fn payment_tags() -> Tags {
    Tags::from_pairs([("payment", "p1")]).expect("a valid tag pair")
}

/// What this application writes beside its events. Its own type and encoding:
/// the typed layer carries the bytes and reads none of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Provenance {
    actor: String,
}

fn by(actor: &str) -> Bytes {
    Json.encode(&Provenance {
        actor: actor.to_owned(),
    })
    .expect("a string encodes")
}

fn actor(metadata: Option<&Bytes>) -> Option<String> {
    metadata.map(|bytes| {
        Json.decode::<Provenance>(bytes)
            .expect("the application's own bytes, without the codec tag")
            .actor
    })
}

/// A payment that nobody may approve for themselves.
#[derive(Debug, Clone)]
struct TwoPeople {
    scope: Tags,
    requested_by: Option<String>,
    amount: u32,
}

impl TwoPeople {
    fn new() -> Self {
        Self {
            scope: payment_tags(),
            requested_by: None,
            amount: 0,
        }
    }
}

impl DecisionModel for TwoPeople {
    type Event = Payment;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, event: Payment) {
        match event {
            Payment::Requested { amount } => self.amount = amount,
            Payment::Approved => {}
        }
    }

    fn apply_delivered(&mut self, delivered: Delivered<Payment>) {
        if matches!(delivered.event(), Payment::Requested { .. }) {
            self.requested_by = actor(delivered.metadata());
        }
        self.apply(delivered.into_event());
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a payment needs a second person")]
struct SamePerson;

async fn request(store: &MemoryEventStore, who: &str) {
    let outcome = commit_with_metadata(
        store,
        TwoPeople::new(),
        &Json,
        by(who),
        Retry::once(),
        |_| Ok::<_, Infallible>(vec![Payment::Requested { amount: 7 }]),
    )
    .await
    .expect("the request lands");
    assert_eq!(outcome.committed().map(|landed| landed.attempts), Some(1));
}

async fn approve(
    store: &MemoryEventStore,
    who: &str,
) -> Result<CommandOutcome, CommandError<happenstance::MemoryStoreError, SamePerson>> {
    let approver = Some(who.to_owned());
    commit_with_metadata(
        store,
        TwoPeople::new(),
        &Json,
        by(who),
        Retry::attempts(NonZeroU32::MIN),
        |payment| {
            assert_eq!(payment.amount, 7, "the default fold still runs");
            if payment.requested_by == approver {
                return Err(SamePerson);
            }
            Ok(vec![Payment::Approved])
        },
    )
    .await
}

async fn stored(store: &MemoryEventStore) -> Vec<SequencedEvent> {
    collect(store.read(&Query::all(), ReadOptions::new()))
        .await
        .expect("a memory read does not fail")
}

/// Every actor the runner delivered, in order.
#[derive(Debug)]
struct Actors {
    id: ProjectionId,
    scope: Tags,
    seen: Vec<Option<String>>,
}

impl Projection for Actors {
    type Event = Payment;
    type Store = MemoryProjectionStore;
    type Error = MemoryProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        delivered: Delivered<Payment>,
        _batch: &mut MemoryProjectionBatch,
    ) -> Result<(), MemoryProjectionStoreError> {
        self.seen.push(actor(delivered.metadata()));
        Ok(())
    }
}

async fn actors(store: &MemoryEventStore) -> Vec<Option<String>> {
    let mut view = Actors {
        id: ProjectionId::from_static("actors"),
        scope: payment_tags(),
        seen: Vec::new(),
    };
    let _ = run_projection(
        store.into(),
        &MemoryProjectionStore::new(),
        &mut view,
        &Json,
        Chunk::of(NonZeroUsize::MIN),
    )
    .await
    .expect("the view catches up");
    view.seen
}

#[tokio::test]
async fn an_actor_written_by_a_command_reaches_a_projection() {
    let store = MemoryEventStore::new();
    request(&store, "ana").await;
    let _ = approve(&store, "ben").await.expect("a second person");

    assert_eq!(
        actors(&store).await,
        [Some("ana".to_owned()), Some("ben".to_owned())]
    );
}

#[tokio::test]
async fn a_decision_can_be_taken_on_who_acted_before() {
    let store = MemoryEventStore::new();
    request(&store, "ana").await;

    let refused = approve(&store, "ana").await;
    assert!(
        matches!(refused, Err(CommandError::Refused(SamePerson))),
        "{refused:?}"
    );
    let _ = approve(&store, "ben").await.expect("a second person");
}

#[tokio::test]
async fn an_event_without_metadata_of_its_own_delivers_none() {
    let store = MemoryEventStore::new();
    // Written by `commit`, which has only ever written the codec tag.
    let _ = commit(&store, TwoPeople::new(), Retry::once(), |_| {
        Ok::<_, Infallible>(vec![Payment::Requested { amount: 7 }])
    })
    .await
    .expect("the command lands");
    // And by a command whose metadata is empty: the frame can't tell the two
    // apart, and says so.
    let empty = Bytes::new();
    let _ = commit_with_metadata(
        &store,
        TwoPeople::new(),
        &Json,
        empty,
        Retry::once(),
        |_| Ok::<_, Infallible>(vec![Payment::Approved]),
    )
    .await
    .expect("the command lands");

    assert_eq!(actors(&store).await, [None, None]);
}

#[tokio::test]
async fn an_event_written_outside_the_typed_layer_delivers_all_of_its_metadata() {
    let store = MemoryEventStore::new();
    let data = Json
        .encode(&Payment::Requested { amount: 7 })
        .expect("encodes");
    let bare = Event::new(REQUESTED, data)
        .expect("a valid type")
        .with_tags(payment_tags())
        .with_metadata(by("ana"));
    store.append(&[bare], None).await.expect("the append lands");

    assert_eq!(actors(&store).await, [Some("ana".to_owned())]);
}

#[tokio::test]
async fn encode_event_builds_the_event_a_command_would_have_written() {
    let store = MemoryEventStore::new();
    request(&store, "ana").await;
    let metadata = by("ana");
    let built = encode_event(&Payment::Requested { amount: 7 }, &Json, Some(&metadata))
        .expect("the event encodes");
    assert_eq!(stored(&store).await[0].event, built);

    let plain = MemoryEventStore::new();
    let _ = commit(&plain, TwoPeople::new(), Retry::once(), |_| {
        Ok::<_, Infallible>(vec![Payment::Requested { amount: 7 }])
    })
    .await
    .expect("the command lands");
    let built =
        encode_event(&Payment::Requested { amount: 7 }, &Json, None).expect("the event encodes");
    assert_eq!(stored(&plain).await[0].event, built);
}

/// #492's own case: a merge rule writes under one codec and a reader holds
/// another.
#[cfg(feature = "postcard")]
#[tokio::test]
async fn an_event_encoded_under_another_codec_still_reads_back() {
    use happenstance::Boundary;

    let store = MemoryEventStore::new();
    let metadata = by("ana");
    let event = encode_event(
        &Payment::Requested { amount: 7 },
        &happenstance::Postcard,
        Some(&metadata),
    )
    .expect("the event encodes");
    store
        .append(&[event], None)
        .await
        .expect("the append lands");

    let mut payment = TwoPeople::new();
    for event in stored(&store).await {
        payment
            .absorb(&event, &Json)
            .expect("the tag names the codec");
    }
    assert_eq!(payment.amount, 7);
    assert_eq!(payment.requested_by.as_deref(), Some("ana"));
}

#[test]
fn a_projection_test_can_hand_apply_its_metadata() {
    let id = happenstance::EventId::new(
        happenstance::StoreId::from_bytes([7; 16]),
        happenstance::SequencePosition::new(1).expect("one is not zero"),
    );
    assert_eq!(Delivered::new(id, Payment::Approved).metadata(), None);
    let delivered = Delivered::new(id, Payment::Approved).with_metadata(by("ana"));
    assert_eq!(actor(delivered.metadata()).as_deref(), Some("ana"));
    // The one value a stored event can't deliver, so a test can't either.
    assert_eq!(delivered.with_metadata(Bytes::new()).metadata(), None);
}

/// Keeps the metadata of every event it folds, exactly as delivered.
#[derive(Debug, Clone)]
struct Raw {
    scope: Tags,
    seen: Vec<Option<Bytes>>,
}

impl Raw {
    fn new() -> Self {
        Self {
            scope: payment_tags(),
            seen: Vec::new(),
        }
    }
}

impl DecisionModel for Raw {
    type Event = Payment;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, _event: Payment) {}

    fn apply_delivered(&mut self, delivered: Delivered<Payment>) {
        self.seen.push(delivered.metadata().cloned());
        self.apply(delivered.into_event());
    }
}

/// The byte that ends the codec tag, and the bytes that begin it, are ordinary
/// bytes in an application's own metadata. A reader that looked for the last
/// terminator, or unframed twice, would lose some of these.
#[tokio::test]
async fn metadata_that_looks_like_the_frame_comes_back_whole() {
    let awkward: [&[u8]; 4] = [
        b"\xff",
        b"a\xffb\xff",
        b"hpst\x01json\xffinner",
        b"\0\xff\0",
    ];
    let store = MemoryEventStore::new();
    for metadata in awkward {
        let _ = commit_with_metadata(&store, Raw::new(), &Json, metadata, Retry::once(), |_| {
            Ok::<_, Infallible>(vec![Payment::Approved])
        })
        .await
        .expect("the command lands");
    }

    let expected: Vec<Option<Bytes>> = awkward
        .iter()
        .map(|metadata| Some(Bytes::from_static(metadata)))
        .collect();
    let outcome = commit(&store, (Raw::new(), Raw::new()), Retry::once(), |both| {
        assert_eq!(both.0.seen, expected);
        assert_eq!(both.1.seen, expected);
        Ok::<_, Infallible>(Vec::new())
    })
    .await
    .expect("the read decodes");
    assert_eq!(outcome, CommandOutcome::Nothing);
}

#[tokio::test]
async fn a_retried_command_still_carries_its_metadata() {
    let fixture = MemoryFixture::new();
    let store = FaultyStore::new(fixture.connect().await).violate_next(1);
    let retry = Retry::attempts(NonZeroU32::MIN.saturating_add(1));

    let landed = commit_with_metadata(&store, Raw::new(), &Json, by("ana"), retry, |_| {
        Ok::<_, Infallible>(vec![Payment::Approved])
    })
    .await
    .expect("the second attempt lands");
    assert_eq!(landed.committed().map(|landed| landed.attempts), Some(2));

    let _ = commit(&store, Raw::new(), Retry::once(), |held| {
        assert_eq!(held.seen, [Some(by("ana"))]);
        Ok::<_, Infallible>(Vec::new())
    })
    .await
    .expect("the read decodes");
}

#[tokio::test]
async fn a_model_that_decides_on_who_acted_can_be_tested_without_a_store() {
    given(TwoPeople::new())
        .event_with_metadata(&Payment::Requested { amount: 7 }, &by("ana"))
        .expect("the event encodes")
        .when(|payment: &TwoPeople| {
            assert_eq!(payment.requested_by.as_deref(), Some("ana"));
            Ok::<_, Infallible>(vec![Payment::Approved])
        })
        .await
        .expect("the read decodes")
        .then(&[Payment::Approved]);
}
