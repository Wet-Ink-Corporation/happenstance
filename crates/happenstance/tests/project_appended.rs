//! `project_appended` against the runner it stands in for (#804), in memory.
//!
//! What a rollback does to it is a store's business, so that is tested over a
//! Durable Object's transaction, in `happenstance-cloudflare` and
//! `harness/workerd`.
#![cfg(all(feature = "memory", feature = "json"))]

use core::future::pending;
use core::num::NonZeroUsize;

use happenstance::bytes::Bytes;
use happenstance::{
    Appended, AppendedError, ApplyFailure, Authority, Checkpoint, Chunk, Codec, CodecError,
    Delivered, DomainEvent, Event, EventStore, EventType, Json, MemoryEventStore,
    MemoryProjectionBatch, MemoryProjectionStore, MemoryProjectionStoreError, MemoryStoreError,
    Policy, Projection, ProjectionError, ProjectionId, ProjectionStore, SequencePosition, Tags,
    checkpoint_id, project_appended, query_checkpoint_id, run_projection, source_checkpoint_id,
};

const SOLD: EventType = EventType::from_static("SeatSold");

/// One seat sold, for so much.
#[derive(Debug)]
struct Sold(u64);

impl DomainEvent for Sold {
    const EVENT_TYPES: &'static [EventType] = &[SOLD];

    fn event_type(&self) -> EventType {
        SOLD
    }

    fn tags(&self) -> Tags {
        Tags::empty()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(&self.0)
    }

    fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data).map(Self)
    }
}

/// A projection's own refusal, or its store's.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    #[error("a free seat is no sale")]
    Free,
    #[error(transparent)]
    Store(#[from] MemoryProjectionStoreError),
}

/// Where a view waits for something that never comes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Waits {
    Never,
    InApply,
    InOnError,
}

/// One row per sale, under the event's identity. It refuses a price of zero.
struct Prices {
    id: ProjectionId,
    scopes: Vec<Tags>,
    policy: Policy,
    waits: Waits,
}

impl Prices {
    fn over(shows: &[&str]) -> Self {
        Self {
            id: ProjectionId::from_static("prices"),
            scopes: shows.iter().map(|show| tagged(show)).collect(),
            policy: Policy::Halt,
            waits: Waits::Never,
        }
    }

    fn skipping(self) -> Self {
        Self {
            policy: Policy::Skip,
            ..self
        }
    }

    fn waiting(self, waits: Waits) -> Self {
        Self { waits, ..self }
    }
}

impl Projection for Prices {
    type Event = Sold;
    type Store = MemoryProjectionStore;
    type Error = Refusal;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        // Not read once `scopes` is overridden.
        &self.scopes[0]
    }

    fn scopes(&self) -> &[Tags] {
        &self.scopes
    }

    async fn apply(
        &mut self,
        sale: Delivered<Sold>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<(), Refusal> {
        if self.waits == Waits::InApply {
            pending::<()>().await;
        }
        if sale.event().0 == 0 {
            return Err(Refusal::Free);
        }
        batch.write(sale.id().to_string(), sale.event().0);
        Ok(())
    }

    async fn on_error(
        &mut self,
        failure: &ApplyFailure<'_, Refusal>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<Policy, Refusal> {
        if self.waits == Waits::InOnError {
            pending::<()>().await;
        }
        batch.write(format!("refused {}", failure.id()), 0);
        Ok(self.policy)
    }
}

fn tagged(show: &str) -> Tags {
    Tags::from_pairs([("show", show)]).expect("a valid tag")
}

fn sold(show: &str, price: u64) -> Event {
    let data = Sold(price).encode(&Json).expect("it encodes");
    Event::new(SOLD, data)
        .expect("a valid event type")
        .with_tags(tagged(show))
}

/// An event no view here wants, under a tag every one of them follows.
fn opened(show: &str) -> Event {
    Event::new("DoorsOpened", "{}")
        .expect("a valid event type")
        .with_tags(tagged(show))
}

type Stopped = AppendedError<MemoryStoreError, MemoryProjectionStoreError, Refusal>;

/// A log and a view's store, with the view written beside every append.
#[derive(Default)]
struct Stores {
    log: MemoryEventStore,
    models: MemoryProjectionStore,
}

impl Stores {
    async fn append(&self, events: &[Event]) -> SequencePosition {
        self.log.append(events, None).await.expect("it lands")
    }

    fn project(&self, view: &mut Prices, appended: &[Event]) -> Result<Appended, Stopped> {
        project_appended((&self.log).into(), &self.models, view, &Json, appended)
    }

    /// The append and the view, as an application would make them.
    async fn save(&self, view: &mut Prices, events: &[Event]) -> Appended {
        self.append(events).await;
        self.project(view, events).expect("nothing refuses")
    }

    /// The runner, to the end of the log. How many events it applied.
    async fn run(&self, view: &mut Prices) -> usize {
        let chunk = Chunk::of(NonZeroUsize::MIN);
        run_projection((&self.log).into(), &self.models, view, &Json, chunk)
            .await
            .expect("the run finishes")
            .applied
    }

    async fn checkpoint(&self, id: &ProjectionId) -> Checkpoint {
        self.models.checkpoint(id).await.expect("it reads")
    }

    /// The view's own checkpoint, under the runner's name for it.
    async fn through(&self, view: &Prices) -> Checkpoint {
        self.checkpoint(&checkpoint_id(view).expect("a valid id"))
            .await
    }
}

/// How many events `outcome` says it applied and skipped, if it projected.
fn counted(outcome: Appended) -> Option<(usize, usize)> {
    match outcome {
        Appended::Projected(done) => Some((done.applied, done.skipped)),
        _ => None,
    }
}

/// Saves that each bring the view along leave the rows and all three
/// checkpoints one run over the same log leaves, and nothing for a run to do.
///
/// Rejects a helper that commits under the projection's bare id, which a run
/// does not find, and one that leaves out the source pin or the query record.
#[tokio::test]
async fn saves_leave_what_a_run_over_the_same_log_leaves() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet", "lear"]).skipping();
    let saves: [&[Event]; 6] = [
        &[opened("hamlet")],
        &[sold("hamlet", 10)],
        &[sold("macbeth", 99)],
        &[sold("lear", 20), opened("lear"), sold("hamlet", 0)],
        &[opened("lear")],
        &[sold("macbeth", 98), sold("lear", 30)],
    ];
    let mut outcomes = Vec::new();
    for events in saves {
        outcomes.push(counted(stores.save(&mut view, events).await));
    }
    assert_eq!(
        outcomes,
        [None, Some((1, 0)), None, Some((1, 1)), None, Some((1, 0))]
    );

    // The runner, over the same log and into a store of its own.
    let models = MemoryProjectionStore::new();
    let mut other = Prices::over(&["hamlet", "lear"]).skipping();
    let chunk = Chunk::of(NonZeroUsize::MIN);
    let run = run_projection((&stores.log).into(), &models, &mut other, &Json, chunk)
        .await
        .expect("the run finishes");

    assert_eq!((run.applied, run.skipped), (3, 1));
    assert_eq!(stores.models.snapshot(), models.snapshot());
    for id in [
        checkpoint_id(&view),
        source_checkpoint_id(&view),
        query_checkpoint_id(&view),
    ] {
        let id = id.expect("a valid id");
        let ran = models.checkpoint(&id).await.expect("it reads");
        assert_ne!(ran, Checkpoint::NeverRun, "the control: {id} was written");
        assert_eq!(stores.checkpoint(&id).await, ran, "{id}");
    }
    assert_eq!(stores.run(&mut view).await, 0);
}

/// A view that missed an event is left alone, and is current again after a run.
///
/// Rejects a helper that applies the new event and moves the checkpoint past
/// the missed one, which no run would ever look at again.
#[tokio::test]
async fn a_view_that_missed_an_event_is_left_to_the_runner() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    let first = stores.append(&[sold("hamlet", 10)]).await;
    assert_eq!(stores.run(&mut view).await, 1);
    stores.append(&[sold("hamlet", 20)]).await;

    let behind = stores.save(&mut view, &[sold("hamlet", 30)]).await;

    assert_eq!(behind, Appended::Behind);
    assert_eq!(stores.models.len(), 1);
    assert_eq!(
        stores.through(&view).await,
        Checkpoint::Live { through: first }
    );

    assert_eq!(stores.run(&mut view).await, 2);
    let current = stores.save(&mut view, &[sold("hamlet", 40)]).await;
    assert_eq!(counted(current), Some((1, 0)));
    assert_eq!(stores.models.len(), 4);
}

/// A view over a log that existed before it is behind until a run builds it.
#[tokio::test]
async fn a_new_view_over_an_old_log_is_behind() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    stores.append(&[sold("hamlet", 10)]).await;

    let behind = stores.save(&mut view, &[sold("hamlet", 20)]).await;

    assert_eq!(behind, Appended::Behind);
    assert_eq!(stores.through(&view).await, Checkpoint::NeverRun);
}

/// Events the view does not want cost it nothing: not even the two marks.
#[tokio::test]
async fn events_the_view_does_not_want_touch_nothing() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);

    let outcome = stores
        .save(&mut view, &[opened("hamlet"), sold("lear", 10)])
        .await;

    assert_eq!(outcome, Appended::Unaffected);
    let pin = source_checkpoint_id(&view).expect("a valid id");
    assert_eq!(stores.checkpoint(&pin).await, Checkpoint::NeverRun);
}

/// Calling it twice for one append applies the event once.
#[tokio::test]
async fn a_second_call_applies_nothing() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    let events = [sold("hamlet", 10)];
    let first = stores.save(&mut view, &events).await;
    assert_eq!(counted(first), Some((1, 0)));

    let second = stores.project(&mut view, &events).expect("it is current");

    assert_eq!(counted(second), Some((0, 0)));
}

/// A slice that names more than was appended cannot hide a missed event: what
/// is applied is what the log holds.
///
/// Rejects a helper that builds its deliveries from the slice.
#[tokio::test]
async fn a_slice_that_names_too_much_skips_no_event() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    stores.append(&[sold("hamlet", 10)]).await;
    stores.append(&[sold("hamlet", 20)]).await;

    let claimed = [sold("hamlet", 20), sold("hamlet", 30)];
    let outcome = stores.project(&mut view, &claimed).expect("it applies");

    assert_eq!(counted(outcome), Some((2, 0)));
    let prices: Vec<u64> = stores.models.snapshot().into_values().collect();
    assert_eq!(prices, [10, 20]);
}

/// A rebuild in progress is left to whoever is doing it (PS-24).
///
/// Rejects a helper that commits `Live` over a half-built view.
#[tokio::test]
async fn a_view_being_rebuilt_is_left_alone() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    let through = stores.append(&[sold("hamlet", 10)]).await;
    let id = checkpoint_id(&view).expect("a valid id");
    let batch = stores.models.begin().await.expect("it opens");
    stores
        .models
        .commit(batch, &id, through, Authority::Rebuilding)
        .await
        .expect("it commits");

    let outcome = stores.save(&mut view, &[sold("hamlet", 20)]).await;

    assert_eq!(outcome, Appended::Rebuilding { through });
    assert_eq!(
        stores.through(&view).await,
        Checkpoint::Rebuilding { through }
    );
}

/// A changed query (PS-42) and another log (PS-40) stop it, as they stop a run.
#[tokio::test]
async fn it_refuses_a_changed_query_and_another_log() {
    let stores = Stores::default();
    let events = [sold("hamlet", 10)];
    let built = stores.save(&mut Prices::over(&["hamlet"]), &events).await;
    assert_eq!(counted(built), Some((1, 0)));

    let mut wider = Prices::over(&["hamlet", "lear"]);
    stores.append(&events).await;
    assert!(matches!(
        stores.project(&mut wider, &events),
        Err(AppendedError::Stopped(ProjectionError::QueryChanged { .. }))
    ));

    let elsewhere = Stores {
        log: MemoryEventStore::new(),
        models: stores.models,
    };
    elsewhere.append(&events).await;
    assert!(matches!(
        elsewhere.project(&mut Prices::over(&["hamlet"]), &events),
        Err(AppendedError::Stopped(
            ProjectionError::SourceChanged { .. }
        ))
    ));
    assert_eq!(elsewhere.models.len(), 1);
}

/// An event `apply` refuses stops it with a run's error, at the event's own
/// position, and the event before it in the batch is not kept either.
#[tokio::test]
async fn a_refused_event_moves_nothing() {
    let stores = Stores::default();
    let mut view = Prices::over(&["hamlet"]);
    let events = [sold("hamlet", 10), sold("hamlet", 0)];
    let last = stores.append(&events).await;

    let stopped = stores.project(&mut view, &events);

    let Err(AppendedError::Stopped(error)) = stopped else {
        panic!("a price of zero is refused: {stopped:?}");
    };
    assert!(matches!(
        error,
        ProjectionError::Apply {
            source: Refusal::Free,
            ..
        }
    ));
    assert_eq!(error.position(), Some(last));
    assert!(stores.models.is_empty());
    assert_eq!(stores.through(&view).await, Checkpoint::NeverRun);
}

/// An `apply` or an `on_error` that waits is an error, and moves nothing.
///
/// Rejects a helper that drops a pending future and reports success.
#[tokio::test]
async fn a_projection_that_waits_is_refused() {
    for waits in [Waits::InApply, Waits::InOnError] {
        let stores = Stores::default();
        let mut view = Prices::over(&["hamlet"]).waiting(waits);
        let events = [sold("hamlet", 10), sold("hamlet", 0)];
        stores.append(&events).await;

        let stopped = stores.project(&mut view, &events);

        assert!(matches!(stopped, Err(AppendedError::Waited)), "{stopped:?}");
        assert!(stores.models.is_empty());
        assert_eq!(stores.through(&view).await, Checkpoint::NeverRun);
    }
}
