//! The command loop folds a read as it arrives, and derives its query per read.
//!
//! Two properties a test over a finished outcome cannot see (#599): a loop that
//! gathered the whole boundary first, or asked the model for its query again
//! for every event, reaches the same decision.

#![cfg(all(feature = "memory", feature = "json"))]

use core::convert::Infallible;
use core::pin::Pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::{Context, Poll};
use std::sync::Arc;

use futures_core::Stream;
use happenstance::bytes::Bytes;
use happenstance::{
    AppendCondition, AppendError, Boundary, Codec, CodecError, CommandError, DecisionModel,
    DomainEvent, Event, EventId, EventStore, EventType, Json, MemoryEventStore, MemoryStoreError,
    Query, ReadOptions, Retry, SendEventStore, SequencePosition, SequencedEvent, Tags, commit_with,
};
use serde::{Deserialize, Serialize};

const PASSED: EventType = EventType::from_static("TurnstilePassed");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Passed;

impl DomainEvent for Passed {
    const EVENT_TYPES: &'static [EventType] = &[PASSED];

    fn event_type(&self) -> EventType {
        PASSED
    }

    fn tags(&self) -> Tags {
        gate()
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

/// A model that reports to the test what the loop asks of it.
///
/// `Arc`s rather than plain counts because the loop folds a *clone*, and what
/// is being counted is the loop's behaviour rather than the model's state.
#[derive(Debug, Clone)]
struct Observed {
    scope: Tags,
    folded: Arc<AtomicU32>,
    asked: Arc<AtomicU32>,
}

impl Observed {
    fn new() -> Self {
        Self {
            scope: gate(),
            folded: Arc::new(AtomicU32::new(0)),
            asked: Arc::new(AtomicU32::new(0)),
        }
    }
}

impl DecisionModel for Observed {
    type Event = Passed;

    fn scope(&self) -> &Tags {
        self.asked.fetch_add(1, Ordering::Relaxed);
        &self.scope
    }

    fn apply(&mut self, _event: Passed) {
        self.folded.fetch_add(1, Ordering::Relaxed);
    }
}

fn gate() -> Tags {
    Tags::from_pairs([("gate", "north")]).expect("a valid tag pair")
}

fn passed() -> Event {
    let payload = Passed.encode(&Json).expect("the fixture encodes");
    Event::new(PASSED, payload)
        .expect("a valid event type")
        .with_tags(gate())
}

fn holding(count: usize) -> MemoryEventStore {
    MemoryEventStore::with_events(core::iter::repeat_with(passed).take(count))
}

/// A store whose stream records how far behind the fold it was at each pull.
struct Paced {
    inner: MemoryEventStore,
    folded: Arc<AtomicU32>,
    /// The most events ever handed over and not yet folded.
    furthest_ahead: AtomicU32,
    /// Streams handed out and not yet dropped.
    open: AtomicU32,
}

impl Paced {
    fn over(count: usize, model: &Observed) -> Self {
        Self {
            inner: holding(count),
            folded: Arc::clone(&model.folded),
            furthest_ahead: AtomicU32::new(0),
            open: AtomicU32::new(0),
        }
    }
}

impl<S> Drop for PacedStream<'_, S> {
    fn drop(&mut self) {
        self.store.open.fetch_sub(1, Ordering::Relaxed);
    }
}

struct PacedStream<'a, S> {
    inner: Pin<Box<S>>,
    yielded: u32,
    store: &'a Paced,
}

impl<S: Stream> Stream for PacedStream<'_, S> {
    type Item = S::Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<S::Item>> {
        let ahead = self.yielded - self.store.folded.load(Ordering::Relaxed);
        self.store
            .furthest_ahead
            .fetch_max(ahead, Ordering::Relaxed);

        let polled = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(Some(_)) = &polled {
            self.yielded += 1;
        }
        polled
    }
}

impl EventStore for Paced {
    type Error = MemoryStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        self.open.fetch_add(1, Ordering::Relaxed);
        PacedStream {
            inner: Box::pin(EventStore::read(&self.inner, query, options)),
            yielded: 0,
            store: self,
        }
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        assert_eq!(self.open.load(Ordering::Relaxed), 0, "open at the append");
        EventStore::append(&self.inner, events, condition).await
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        EventStore::head(&self.inner).await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        EventStore::contains_event_id(&self.inner, id).await
    }
}

/// Every event is folded before the next one is asked for.
///
/// Rejects collecting the read into a `Vec` and folding that: there the stream
/// is fifty events ahead by its last pull.
#[tokio::test]
async fn each_event_is_folded_before_the_next_is_read() {
    let model = Observed::new();
    let store = Paced::over(50, &model);

    let _nothing = commit_with(&store, model, &Json, Retry::once(), |_: &Observed| {
        Ok::<Vec<Passed>, Infallible>(Vec::new())
    })
    .await
    .expect("a decision that appends nothing succeeds");

    assert_eq!(store.folded.load(Ordering::Relaxed), 50);
    assert_eq!(store.furthest_ahead.load(Ordering::Relaxed), 0);
}

/// The read is closed before the caller decides and before the append.
///
/// A stream over Postgres holds a pooled connection and a snapshot until it is
/// dropped. Rejects a loop that keeps it alive to the end of the attempt, whose
/// append then waits for a connection the same task is holding.
#[tokio::test]
async fn the_read_is_closed_before_the_decision_and_the_append() {
    let model = Observed::new();
    let store = Paced::over(3, &model);

    let done = commit_with(&store, model, &Json, Retry::once(), |_: &Observed| {
        assert_eq!(
            store.open.load(Ordering::Relaxed),
            0,
            "open at the decision"
        );
        Ok::<_, Infallible>(vec![Passed])
    })
    .await
    .expect("an uncontended command commits")
    .committed()
    .expect("one event was decided");

    assert_eq!(
        Some(done.position),
        store.inner.snapshot().last().map(|event| event.position)
    );
}

/// Counts what it folds, within one scope.
#[derive(Debug, Clone)]
struct Tally {
    scope: Tags,
    seen: u32,
}

impl Tally {
    fn of(key: &str, value: &str) -> Self {
        Self {
            scope: Tags::from_pairs([(key, value)]).expect("a valid tag pair"),
            seen: 0,
        }
    }
}

impl DecisionModel for Tally {
    type Event = Passed;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, _event: Passed) {
        self.seen += 1;
    }
}

/// Each member of a tuple folds what its own query nominated, through `commit`.
///
/// The members share an event type, so only their scopes tell them apart.
/// Rejects handing every event to every member, which counts four and four, and
/// asking one member against its sibling's query, which swaps the two counts.
#[tokio::test]
async fn commit_routes_each_event_to_the_members_that_nominated_it() {
    let tagged = |pairs: &[(&str, &str)]| {
        passed().with_tags(Tags::from_pairs(pairs.iter().copied()).expect("valid tag pairs"))
    };
    let store = MemoryEventStore::with_events([
        tagged(&[("gate", "north")]),
        tagged(&[("day", "monday")]),
        tagged(&[("day", "monday")]),
        tagged(&[("gate", "north"), ("day", "monday")]),
        tagged(&[("gate", "south")]),
    ]);

    let mut folded = None;
    let _nothing = commit_with(
        &store,
        (Tally::of("gate", "north"), Tally::of("day", "monday")),
        &Json,
        Retry::once(),
        |(gate, day): &(Tally, Tally)| {
            folded = Some((gate.seen, day.seen));
            Ok::<Vec<Passed>, Infallible>(Vec::new())
        },
    )
    .await
    .expect("a decision that appends nothing succeeds");

    assert_eq!(folded, Some((2, 3)));
}

/// A store whose read yields one payload no codec can decode, then fails.
struct Torn {
    first: SequencedEvent,
}

#[derive(Debug)]
struct Unplugged;

impl core::fmt::Display for Unplugged {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("the connection was lost")
    }
}

impl core::error::Error for Unplugged {}

struct Scripted<I>(I);

impl<I: Iterator + Unpin> Stream for Scripted<I> {
    type Item = I::Item;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<I::Item>> {
        Poll::Ready(self.0.next())
    }
}

impl EventStore for Torn {
    type Error = Unplugged;

    fn read(
        &self,
        _query: &Query,
        _options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        Scripted([Ok(self.first.clone()), Err(Unplugged)].into_iter())
    }

    async fn append(
        &self,
        _events: &[Event],
        _condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        Err(AppendError::Store(Unplugged))
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        Err(Unplugged)
    }

    async fn contains_event_id(&self, _id: EventId) -> Result<bool, Self::Error> {
        Err(Unplugged)
    }
}

/// An undecodable event is reported when it is reached.
///
/// The read fails after it, and collecting first reported that failure and
/// never named the event.
#[tokio::test]
async fn an_undecodable_event_is_reported_before_a_later_read_failure() {
    let unreadable = Event::new(PASSED, &b"not json"[..])
        .expect("a valid event type")
        .with_tags(gate());
    let first = MemoryEventStore::with_events([unreadable])
        .snapshot()
        .pop()
        .expect("one event was seeded");
    let at = first.position;

    let refused = commit_with(
        &Torn { first },
        Observed::new(),
        &Json,
        Retry::once(),
        |_: &Observed| Ok::<Vec<Passed>, Infallible>(Vec::new()),
    )
    .await
    .expect_err("the first event cannot be decoded");

    assert!(
        matches!(refused, CommandError::Decode { position, .. } if position == at),
        "expected the event at {at} to be named, got {refused:?}"
    );
}

/// The query is derived per read, so its cost does not grow with the boundary.
///
/// Counted through `scope`, which only a derivation calls. Rejects a loop that
/// folds through `Boundary::absorb`, which derives it again for every event.
#[tokio::test]
async fn the_query_is_not_derived_again_for_every_event() {
    let mut asked = Vec::new();
    for count in [1, 50] {
        let model = Observed::new();
        let asks = Arc::clone(&model.asked);
        let pair = (model.clone(), model);

        let _nothing = commit_with(
            &holding(count),
            pair,
            &Json,
            Retry::once(),
            |_: &(Observed, Observed)| Ok::<Vec<Passed>, Infallible>(Vec::new()),
        )
        .await
        .expect("a decision that appends nothing succeeds");

        asked.push(asks.load(Ordering::Relaxed));
    }

    assert_eq!(asked.first(), asked.last(), "one event, then fifty");
}

/// A function generic over the boundary can still spawn the loop.
///
/// The loop holds what the boundary nominated across the read's awaits. That
/// type promises `Send` itself; if it did not, this would not compile without a
/// bound no caller could be expected to know about.
fn spawns_over_any_boundary<S, B>(store: Arc<S>, boundary: B) -> tokio::task::JoinHandle<bool>
where
    S: SendEventStore + Send + Sync + 'static,
    B: Boundary + Clone + Send + Sync + 'static,
    B::Event: Send,
{
    tokio::spawn(async move {
        commit_with(&*store, boundary, &Json, Retry::once(), |_: &B| {
            Ok::<Vec<B::Event>, Infallible>(Vec::new())
        })
        .await
        .is_ok()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_loop_spawns_over_a_generic_boundary() {
    let pair = (Observed::new(), Observed::new());

    assert!(
        spawns_over_any_boundary(Arc::new(holding(3)), pair)
            .await
            .expect("the spawned task did not panic")
    );
}
