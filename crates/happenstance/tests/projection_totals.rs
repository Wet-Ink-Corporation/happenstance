//! A read model that counts must come through a restart and a retry (#560).
//!
//! Every counting example this crate published kept its total in a field:
//! `self.sold += 1; batch.write("sold", self.sold)`. The runner commits the
//! rows and the checkpoint together, and it can do nothing about the field.
//! After a restart the field is zero while the checkpoint is not, so the next
//! event overwrites the stored total with 1. After a discarded chunk the field
//! keeps what the store threw away, so the retry counts the same event twice.
//! Neither reports an error.
//!
//! [`OnSelf`] is that projection, kept here as the named wrong implementation.
//! [`PerEvent`] is the shape the examples teach instead: one row per event,
//! keyed by the event's own identity, and the total is the rows. Both run the
//! same two scenarios, so a scenario that stopped catching the defect fails
//! here too.
//!
//! The last test reads this crate's sources and the guide for the one-line
//! spelling those examples used, `batch.write(.., self.x)`. It does not see a
//! call wrapped over several lines, a field copied into a local first, or a
//! total bound into SQL.
#![cfg(all(feature = "memory", feature = "json"))]

use core::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use happenstance::bytes::Bytes;
use happenstance::{
    Chunk, Codec, CodecError, Delivered, DomainEvent, Event, EventStore, EventType, Json,
    MemoryEventStore, MemoryProjectionBatch, MemoryProjectionStore, MemoryProjectionStoreError,
    Projection, ProjectionError, ProjectionId, Tags, run_projection,
};
use happenstance_testkit::block_on;

const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");

#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum Seat {
    Taken,
}

impl DomainEvent for Seat {
    const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];

    fn event_type(&self) -> EventType {
        SEAT_TAKEN
    }

    fn tags(&self) -> Tags {
        Tags::empty()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

/// A counting projection, and how a reader gets its total back.
trait Counts: Projection<Event = Seat, Store = MemoryProjectionStore> {
    /// What a process builds when it starts.
    fn fresh() -> Self;

    /// The total a reader of the store sees.
    fn total(models: &MemoryProjectionStore) -> u64;
}

/// The wrong implementation: the total lives in a field.
struct OnSelf {
    id: ProjectionId,
    scope: Tags,
    sold: u64,
}

impl Projection for OnSelf {
    type Event = Seat;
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
        _: Delivered<Seat>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<(), MemoryProjectionStoreError> {
        self.sold += 1;
        batch.write("sold", self.sold);
        Ok(())
    }
}

impl Counts for OnSelf {
    fn fresh() -> Self {
        Self {
            id: ProjectionId::from_static("seats_sold"),
            scope: Tags::empty(),
            sold: 0,
        }
    }

    fn total(models: &MemoryProjectionStore) -> u64 {
        models.get("sold").unwrap_or(0)
    }
}

/// The shape the examples teach: one row per event, and no state.
struct PerEvent {
    id: ProjectionId,
    scope: Tags,
}

impl Projection for PerEvent {
    type Event = Seat;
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
        sale: Delivered<Seat>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<(), MemoryProjectionStoreError> {
        batch.write(sale.id().to_string(), 1);
        Ok(())
    }
}

impl Counts for PerEvent {
    fn fresh() -> Self {
        Self {
            id: ProjectionId::from_static("seats_sold"),
            scope: Tags::empty(),
        }
    }

    fn total(models: &MemoryProjectionStore) -> u64 {
        models.snapshot().values().sum()
    }
}

fn taken() -> Event {
    let payload = Json.encode(&Seat::Taken).expect("the fixture encodes");
    Event::new(SEAT_TAKEN, payload).expect("a valid event type")
}

fn chunk(n: usize) -> Chunk {
    Chunk::of(NonZeroUsize::new(n).expect("a non-zero chunk"))
}

/// Two sales, then a new process over the same stores, then a third sale.
async fn total_after_a_restart<P: Counts>() -> u64 {
    let events = MemoryEventStore::new();
    let models = MemoryProjectionStore::new();
    events
        .append(&[taken(), taken()], None)
        .await
        .expect("two sales");
    let mut before = P::fresh();
    let first = run_projection((&events).into(), &models, &mut before, &Json, chunk(64))
        .await
        .expect("the first run");
    assert_eq!(first.applied, 2);
    drop(before);

    events.append(&[taken()], None).await.expect("a third sale");
    let mut after = P::fresh();
    let second = run_projection((&events).into(), &models, &mut after, &Json, chunk(64))
        .await
        .expect("the second run");
    assert_eq!(second.applied, 1, "the checkpoint survived the restart");
    P::total(&models)
}

/// One sale and an unreadable event in one chunk, which is discarded whole.
/// The same value then runs again, a chunk per event, so the sale commits.
async fn total_after_a_retry<P: Counts>() -> u64 {
    let events = MemoryEventStore::new();
    let models = MemoryProjectionStore::new();
    let unreadable = Event::new(SEAT_TAKEN, &b"unreadable"[..]).expect("a valid event type");
    events
        .append(&[taken(), unreadable], None)
        .await
        .expect("a sale and a poisoned event");

    let mut projection = P::fresh();
    let discarded = run_projection((&events).into(), &models, &mut projection, &Json, chunk(64))
        .await
        .expect_err("the second event does not decode");
    assert!(matches!(
        discarded,
        ProjectionError::Decode { progress, .. } if progress.applied == 0
    ));
    assert!(models.is_empty(), "the whole chunk was discarded");

    let retried = run_projection((&events).into(), &models, &mut projection, &Json, chunk(1))
        .await
        .expect_err("the second event still does not decode");
    assert!(matches!(
        retried,
        ProjectionError::Decode { progress, .. } if progress.applied == 1
    ));
    P::total(&models)
}

#[test]
fn a_row_per_event_survives_a_restart() {
    assert_eq!(block_on(total_after_a_restart::<PerEvent>()), 3);
}

#[test]
fn a_row_per_event_survives_a_retry() {
    assert_eq!(block_on(total_after_a_retry::<PerEvent>()), 1);
}

/// Three seats were sold, and the store says one.
#[test]
fn a_total_on_self_is_overwritten_after_a_restart() {
    assert_eq!(block_on(total_after_a_restart::<OnSelf>()), 1);
}

/// One seat was sold, and the store says two.
#[test]
fn a_total_on_self_counts_twice_after_a_retry() {
    assert_eq!(block_on(total_after_a_retry::<OnSelf>()), 2);
}

/// Whether a line writes a field of the projection into the batch as a value.
///
/// The value is what follows the last comma, so a key taken from `self`, as a
/// view's own name is, does not count.
fn writes_a_field(line: &str) -> bool {
    line.split_once("batch.write(")
        .and_then(|(_, arguments)| arguments.rsplit_once(','))
        .is_some_and(|(_, value)| value.trim_start().starts_with("self."))
}

/// Every `.rs` or `.md` file under `dir`, at any depth.
fn pages(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a readable directory") {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            pages(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "md") {
            out.push(path);
        }
    }
}

/// No published example teaches [`OnSelf`]'s shape.
///
/// Reads this crate's sources and, in the repository, the guide. The guide is
/// not in the published package, so it is read only where it exists.
#[test]
fn no_published_example_writes_a_total_from_self() {
    assert!(writes_a_field(
        "///         batch.write(\"sold\", self.sold);"
    ));
    assert!(writes_a_field("batch.write(self.id.as_str(), self.sold);"));
    assert!(!writes_a_field("batch.write(self.id.as_str(), 1);"));

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![root.join("README.md")];
    pages(&root.join("src"), &mut files);
    let guide = root.join("../../docs");
    if guide.is_dir() {
        pages(&guide, &mut files);
    }

    let mut wrong = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("valid utf-8");
        for (index, line) in text.lines().enumerate() {
            if writes_a_field(line) {
                wrong.push(format!("{}:{}", file.display(), index + 1));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "these examples store a total kept on `self`, which is wrong after a \
         restart or a retry: {wrong:#?}"
    );
}
