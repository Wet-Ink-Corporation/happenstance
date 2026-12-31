//! What the `tracing` feature says, and what it must never say (#606,
//! ADR-0132).
//!
//! The subscriber is written here rather than taken from a crate, so the
//! feature costs the workspace one dependency and not two. It keeps every span
//! and event with its fields as text, which is what a log line would show, so a
//! payload that leaked into any of them is found by looking for it.

#![cfg(all(
    feature = "tracing",
    feature = "std",
    feature = "memory",
    feature = "json"
))]

use core::cell::Cell;
use core::convert::Infallible;
use core::fmt;
use core::pin::Pin;
use core::task::{Context, Poll};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_core::Stream;
use happenstance::bytes::Bytes;
use happenstance::{
    AppendCondition, AppendError, Chunk, Codec, CodecError, CommandError, CommandOutcome,
    DecisionModel, Delivered, DomainEvent, Event, EventId, EventStore, EventType, Json,
    MemoryEventStore, MemoryProjectionBatch, MemoryProjectionStore, MemoryProjectionStoreError,
    Projection, ProjectionId, Query, ReadOptions, Retry, SequencePosition, SequencedEvent, Tags,
    commit_with, commit_with_metadata, run_fan_out, run_projection,
};
use happenstance_testkit::fixtures::MemoryFixture;
use happenstance_testkit::{FaultyStore, Fixture};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::set_default;
use tracing::{Level, Metadata, Subscriber};

// ---------------------------------------------------------------------------
// The subscriber
// ---------------------------------------------------------------------------

/// One span or event, as a reader of the log would meet it.
#[derive(Debug, Clone)]
struct Line {
    name: String,
    level: Level,
    /// The index of the span this was inside, in [`Seen::lines`].
    parent: Option<usize>,
    fields: Vec<(String, String)>,
}

impl Line {
    fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug, Default)]
struct Seen {
    lines: Vec<Line>,
    /// The spans entered now, outermost first.
    entered: Vec<usize>,
}

impl Seen {
    /// Every line of one name, in the order they were opened.
    fn named(&self, name: &str) -> Vec<&Line> {
        self.lines.iter().filter(|line| line.name == name).collect()
    }

    /// The name of the span `line` was inside.
    fn parent_of(&self, line: &Line) -> Option<&str> {
        self.lines
            .get(line.parent?)
            .map(|parent| parent.name.as_str())
    }
}

/// Keeps everything. Cloned into the subscriber, and read by the test.
#[derive(Debug, Clone, Default)]
struct Capture(Arc<Mutex<Seen>>);

impl Capture {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A span's id is its index in [`Seen::lines`] and one, because an id is never
/// zero.
fn index(id: &Id) -> usize {
    usize::try_from(id.into_u64()).expect("a small index") - 1
}

struct Fields<'a>(&'a mut Vec<(String, String)>);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.push((field.name().to_owned(), format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name().to_owned(), value.to_owned()));
    }
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("happenstance") || metadata.target() == "neighbour"
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let mut seen = self.seen();
        let parent = match span.parent() {
            Some(parent) => Some(index(parent)),
            None => seen.entered.last().copied(),
        };
        let mut fields = Vec::new();
        span.record(&mut Fields(&mut fields));
        seen.lines.push(Line {
            name: span.metadata().name().to_owned(),
            level: *span.metadata().level(),
            parent,
            fields,
        });
        Id::from_u64(u64::try_from(seen.lines.len()).expect("a small index"))
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let mut seen = self.seen();
        let line = seen.lines.get_mut(index(span)).expect("a span this opened");
        values.record(&mut Fields(&mut line.fields));
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut seen = self.seen();
        let parent = match event.parent() {
            Some(parent) => Some(index(parent)),
            None => seen.entered.last().copied(),
        };
        let mut fields = Vec::new();
        event.record(&mut Fields(&mut fields));
        let name = fields
            .iter()
            .find(|(key, _)| key == "message")
            .map(|(_, message)| message.clone())
            .unwrap_or_default();
        seen.lines.push(Line {
            name,
            level: *event.metadata().level(),
            parent,
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.seen().entered.push(index(span));
    }

    fn exit(&self, span: &Id) {
        let left = self.seen().entered.pop();
        assert_eq!(left, Some(index(span)), "spans close in order");
    }
}

// ---------------------------------------------------------------------------
// The domain. Every value a person could have typed holds the word SECRET.
// ---------------------------------------------------------------------------

const TAKEN: EventType = EventType::from_static("SeatTaken");

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Taken {
    by: String,
}

fn taken() -> Taken {
    Taken {
        by: "SECRET-name".to_owned(),
    }
}

fn scope() -> Tags {
    Tags::from_pairs([("person", "SECRET-tag")]).expect("a valid pair")
}

impl DomainEvent for Taken {
    const EVENT_TYPES: &'static [EventType] = &[TAKEN];

    fn event_type(&self) -> EventType {
        TAKEN
    }

    fn tags(&self) -> Tags {
        scope()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

#[derive(Debug, Clone)]
struct Seats {
    scope: Tags,
}

impl DecisionModel for Seats {
    type Event = Taken;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, _: Taken) {}
}

fn seats() -> Seats {
    Seats { scope: scope() }
}

struct SeatView {
    id: ProjectionId,
    scope: Tags,
    /// Whether `apply` gives the executor a turn in the middle of its work.
    yields: bool,
}

impl SeatView {
    fn new(name: &'static str) -> Self {
        Self {
            id: ProjectionId::from_static(name),
            scope: Tags::empty(),
            yields: false,
        }
    }
}

impl Projection for SeatView {
    type Event = Taken;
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
        event: Delivered<Taken>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<(), MemoryProjectionStoreError> {
        if self.yields {
            tokio::task::yield_now().await;
        }
        batch.write(event.id().to_string(), 1);
        Ok(())
    }
}

fn chunk(events: usize) -> Chunk {
    Chunk::of(events.try_into().expect("not zero"))
}

/// A store that holds nothing and cannot write, and whose errors say too much.
struct BrokenDisk {
    /// How many appends answer *busy* before the disk is found to be broken.
    busy: Cell<u32>,
}

impl BrokenDisk {
    const fn after_busy(times: u32) -> Self {
        Self {
            busy: Cell::new(times),
        }
    }
}

/// A read of [`BrokenDisk`].
struct NoEvents;

impl Stream for NoEvents {
    type Item = Result<SequencedEvent, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(None)
    }
}

impl EventStore for BrokenDisk {
    type Error = std::io::Error;

    fn read(
        &self,
        _: &Query,
        _: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        NoEvents
    }

    async fn append(
        &self,
        _: &[Event],
        _: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        if let Some(left) = self.busy.get().checked_sub(1) {
            self.busy.set(left);
            return Err(AppendError::Busy(std::io::Error::other("SECRET-lock")));
        }
        Err(AppendError::Store(std::io::Error::other("SECRET-disk")))
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        Ok(None)
    }

    async fn contains_event_id(&self, _: EventId) -> Result<bool, Self::Error> {
        Ok(false)
    }
}

/// A log of `count` events the views select.
async fn log_of(count: usize) -> MemoryEventStore {
    let events = MemoryEventStore::new();
    for _ in 0..count {
        let event = Event::new("SeatTaken", taken().encode(&Json).expect("it encodes"))
            .expect("a valid event")
            .with_tags(scope());
        EventStore::append(&events, &[event], None)
            .await
            .expect("a memory append");
    }
    events
}

// ---------------------------------------------------------------------------
// The command loop
// ---------------------------------------------------------------------------

/// Two refusals of two kinds, then a commit: one `append` span an attempt, one
/// event a refusal, and the outcome on the command's own span. Rejects a loop
/// that reports only its success, whose contention nobody could see.
#[tokio::test]
async fn a_contended_command_says_how_it_was_decided() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let store = FaultyStore::new(MemoryFixture::new().connect().await)
        .violate_next(1)
        .contend_next(1);
    let retry = Retry::attempts(5.try_into().expect("not zero"));

    let done = commit_with(&store, seats(), &Json, retry, |_: &Seats| {
        Ok::<_, Infallible>(vec![taken(), taken()])
    })
    .await
    .expect("the third attempt lands")
    .committed()
    .expect("two events were decided");
    assert_eq!(done.attempts, 3);

    let seen = capture.seen();
    let commits = seen.named("commit");
    let [commit] = commits.as_slice() else {
        panic!("one span for the command: {commits:?}");
    };
    assert_eq!(commit.level, Level::DEBUG);
    assert_eq!(commit.field("attempts"), Some("3"));
    let position = done.position.get().to_string();
    assert_eq!(commit.field("position"), Some(position.as_str()));

    let appends = seen.named("append");
    let attempts: Vec<_> = appends.iter().map(|line| line.field("attempt")).collect();
    assert_eq!(attempts, [Some("1"), Some("2"), Some("3")]);
    for append in appends {
        assert_eq!(append.field("events"), Some("2"));
        assert_eq!(seen.parent_of(append), Some("commit"));
    }

    // `FaultyStore` contends before it violates, whatever order they were
    // armed in.
    let refusals = seen.named("append refused, deciding again");
    let said: Vec<_> = refusals
        .iter()
        .map(|line| (line.field("attempt"), line.field("busy")))
        .collect();
    assert_eq!(
        said,
        [(Some("1"), Some("true")), (Some("2"), Some("false"))]
    );
    for refusal in refusals {
        assert_eq!(refusal.level, Level::DEBUG);
        assert_eq!(seen.parent_of(refusal), Some("commit"));
    }
}

/// The attempts are said whatever the ending. Rejects a loop that records them
/// only where it commits or gives up: these three lost a race first, and their
/// spans would say nothing of it.
#[tokio::test]
async fn a_command_that_lost_a_race_says_so_however_it_ends() {
    let retry = Retry::attempts(5.try_into().expect("not zero"));
    for ending in [Ending::Nothing, Ending::Refused, Ending::AppendFailed] {
        let capture = Capture::default();
        let _installed = set_default(capture.clone());
        let store = BrokenDisk::after_busy(1);
        let mut asked = 0;

        let ended = commit_with(&store, seats(), &Json, retry, |_: &Seats| {
            asked += 1;
            match ending {
                Ending::Nothing if asked > 1 => Ok(Vec::new()),
                Ending::Refused if asked > 1 => Err(std::io::Error::other("no")),
                Ending::Nothing | Ending::Refused | Ending::AppendFailed => Ok(vec![taken()]),
            }
        })
        .await;
        let as_meant = match ending {
            Ending::Nothing => matches!(ended, Ok(CommandOutcome::Nothing)),
            Ending::Refused => matches!(ended, Err(CommandError::Refused(_))),
            Ending::AppendFailed => matches!(ended, Err(CommandError::Append(_))),
        };
        assert!(as_meant, "{ending:?}: {ended:?}");

        let seen = capture.seen();
        let commits = seen.named("commit");
        let commit = commits.first().expect("a span for the command");
        assert_eq!(commit.field("attempts"), Some("2"), "{ending:?}");
        assert_eq!(commit.field("position"), None, "{ending:?}");
    }
}

/// How a command ends without committing or running out of attempts.
#[derive(Debug, Clone, Copy)]
enum Ending {
    Nothing,
    Refused,
    AppendFailed,
}

/// A command that ran out of attempts says how many it made, and claims no
/// position.
#[tokio::test]
async fn an_exhausted_command_records_its_attempts_and_no_position() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let store = FaultyStore::new(MemoryFixture::new().connect().await).violate_next(9);
    let retry = Retry::attempts(2.try_into().expect("not zero"));

    let refused = commit_with(&store, seats(), &Json, retry, |_: &Seats| {
        Ok::<_, Infallible>(vec![taken()])
    })
    .await;
    assert!(
        matches!(refused, Err(CommandError::Exhausted { attempts: 2, .. })),
        "{refused:?}"
    );

    let seen = capture.seen();
    let commits = seen.named("commit");
    let commit = commits.first().expect("a span for the command");
    assert_eq!(commit.field("attempts"), Some("2"));
    assert_eq!(commit.field("position"), None);
}

// ---------------------------------------------------------------------------
// The runners
// ---------------------------------------------------------------------------

/// Five events in chunks of two are three committed chunks, each naming the
/// view and the position it is durable through. Rejects a runner that reports
/// once at the end, which cannot tell a long rebuild from a hang.
#[tokio::test]
async fn a_run_reports_each_chunk_it_commits() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let events = log_of(5).await;
    let models = MemoryProjectionStore::new();

    let mut view = SeatView::new("seats");
    let ran = run_projection((&events).into(), &models, &mut view, &Json, chunk(2))
        .await
        .expect("the run drains");
    assert_eq!(ran.applied, 5);

    let seen = capture.seen();
    let runs = seen.named("run_projection");
    let [run] = runs.as_slice() else {
        panic!("one span for the run: {runs:?}");
    };
    assert_eq!(run.level, Level::INFO);
    assert_eq!(run.field("views"), Some("1"));

    let chunks = seen.named("chunk");
    assert_eq!(chunks.len(), 3);
    for line in chunks {
        assert_eq!(line.field("projection"), Some("seats"));
        assert_eq!(seen.parent_of(line), Some("run_projection"));
    }

    let committed = seen.named("chunk committed");
    let applied: Vec<_> = committed.iter().map(|line| line.field("applied")).collect();
    assert_eq!(applied, [Some("2"), Some("2"), Some("1")]);
    let snapshot = events.snapshot();
    let through: Vec<_> = [1, 3, 4]
        .iter()
        .map(|&at| snapshot[at].position.get().to_string())
        .collect();
    let reported: Vec<_> = committed.iter().map(|line| line.field("through")).collect();
    let expected: Vec<_> = through.iter().map(|at| Some(at.as_str())).collect();
    assert_eq!(reported, expected);
    for line in committed {
        assert_eq!(line.level, Level::INFO);
        // On the line itself: a reader that prints events and not spans would
        // otherwise see a view with no name.
        assert_eq!(line.field("projection"), Some("seats"));
        assert_eq!(line.field("skipped"), Some("0"));
        assert_eq!(seen.parent_of(line), Some("chunk"));
    }
}

/// Every view of a fan-out reports under its own name.
#[tokio::test]
async fn a_fan_out_reports_each_view_by_name() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let events = log_of(2).await;
    let models = MemoryProjectionStore::new();
    let mut views = [SeatView::new("a"), SeatView::new("b")];

    let fan = run_fan_out((&events).into(), &models, &mut views, &Json, chunk(8)).await;
    assert!(fan.views.iter().all(Result::is_ok));

    let seen = capture.seen();
    let runs = seen.named("run_projection");
    assert_eq!(runs.first().and_then(|run| run.field("views")), Some("2"));
    let committed = seen.named("chunk committed");
    assert_eq!(committed.len(), 2);
    // The line's own name and its span's, which have to agree.
    let mut names: Vec<_> = committed
        .iter()
        .map(|line| {
            let around = line.parent.and_then(|at| seen.lines.get(at));
            let outer = around.and_then(|span| span.field("projection"));
            (line.field("projection"), outer)
        })
        .collect();
    names.sort_unstable();
    assert_eq!(names, [(Some("a"), Some("a")), (Some("b"), Some("b"))]);
}

// ---------------------------------------------------------------------------
// What must not happen
// ---------------------------------------------------------------------------

/// Nothing a person typed reaches a span or an event, on a success or on a
/// failure whose error text quotes the payload. Rejects a field holding the
/// query, whose tags are often the person's own identifier, and one holding
/// the error.
#[tokio::test]
async fn no_payload_tag_metadata_or_error_text_is_recorded() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let events = log_of(1).await;
    // On the event the views below read back as well as on this append.
    let own = "SECRET-metadata";
    let once = Retry::once();
    let landed = commit_with_metadata(&events, seats(), &Json, own, once, |_: &Seats| {
        Ok::<_, Infallible>(vec![taken()])
    })
    .await
    .expect("nothing contends");
    assert!(landed.committed().is_some());
    // Decided again once, then failed: both answers carry an error's text.
    let disk = BrokenDisk::after_busy(1);
    let twice = Retry::attempts(2.try_into().expect("not zero"));
    let broken = commit_with_metadata(&disk, seats(), &Json, own, twice, |_: &Seats| {
        Ok::<_, Infallible>(vec![taken()])
    })
    .await;
    assert!(matches!(broken, Err(CommandError::Append(_))), "{broken:?}");
    let refused = commit_with(&events, seats(), &Json, Retry::once(), |_: &Seats| {
        Err::<Vec<Taken>, _>(std::io::Error::other("SECRET-reason"))
    })
    .await;
    assert!(
        matches!(refused, Err(CommandError::Refused(_))),
        "{refused:?}"
    );
    let models = MemoryProjectionStore::new();
    // Scoped to one person, as a view of one person's data is.
    let scoped = |name| SeatView {
        scope: scope(),
        ..SeatView::new(name)
    };
    let mut view = scoped("seats");
    let ran = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
        .await
        .expect("both events apply");
    assert_eq!(ran.applied, 2);
    let mut both = [scoped("a"), scoped("b")];
    let fan = run_fan_out((&events).into(), &models, &mut both, &Json, chunk(8)).await;
    assert!(fan.views.iter().all(Result::is_ok));
    // A string where a struct belongs: the codec's error quotes it.
    let unreadable = Event::new("SeatTaken", &b"\"SECRET-payload\""[..])
        .expect("a valid event")
        .with_tags(scope());
    EventStore::append(&events, &[unreadable], None)
        .await
        .expect("a memory append");
    run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
        .await
        .expect_err("the last event cannot be read");
    let fan = run_fan_out((&events).into(), &models, &mut both, &Json, chunk(8)).await;
    assert!(fan.views.iter().all(Result::is_err));

    let seen = capture.seen();
    for name in ["commit", "chunk", "append refused, deciding again"] {
        assert!(!seen.named(name).is_empty(), "`{name}` was looked at");
    }
    for line in &seen.lines {
        assert!(!format!("{line:?}").contains("SECRET"), "{line:?}");
    }
}

/// While a view waits, the executor runs somebody else, and what they log is
/// not in this library's span. Rejects a span entered by hand and held across
/// an `.await`, which would claim it.
#[tokio::test]
async fn a_waiting_run_does_not_claim_its_neighbours() {
    let capture = Capture::default();
    let _installed = set_default(capture.clone());
    let events = log_of(1).await;
    let models = MemoryProjectionStore::new();
    let mut view = SeatView::new("seats");
    view.yields = true;

    let (ran, ()) = tokio::join!(
        run_projection((&events).into(), &models, &mut view, &Json, chunk(8)),
        async { tracing::info!(target: "neighbour", "somebody else") },
    );
    assert_eq!(ran.expect("the run drains").applied, 1);

    let seen = capture.seen();
    let others = seen.named("somebody else");
    let other = others.first().expect("the neighbour logged");
    assert_eq!(other.parent, None);
    let committed = seen.named("chunk committed");
    assert_eq!(committed.len(), 1, "after the neighbour's line");
    assert_eq!(seen.entered, [] as [usize; 0], "every span was left");
}
