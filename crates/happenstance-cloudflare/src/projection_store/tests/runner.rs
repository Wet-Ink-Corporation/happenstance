//! `happenstance::run_projection` over this store, with the object's own log as
//! its source.
//!
//! No conformance rule runs the typed runner, and the runner asks for something
//! no rule asks for: before it reads an event it records which log it reads, as a
//! checkpoint whose position is a 63-bit fingerprint (PS-40).

use core::num::NonZeroUsize;

use happenstance::bytes::Bytes;
use happenstance::{
    Chunk, Codec, CodecError, Delivered, DomainEvent, Json, Progressed, Projection, Source,
    SourceMark, checkpoint_id, run_projection,
};
use happenstance_core::{Event, EventStore, EventType, StoreId, Tags};
use wasm_bindgen_test::wasm_bindgen_test;

use super::{
    Authority, Checkpoint, CloudflareBatch, CloudflareProjectionStore,
    CloudflareProjectionStoreError, ProjectionId, SqlStorage, balance, credit, open,
};
use crate::event_store::CloudflareEventStore;
use crate::event_store::MAX_SAFE_POSITION;

const DEPOSITED: EventType = EventType::from_static("Deposited");

/// An amount paid into account `a`.
#[derive(Debug)]
struct Deposited(i64);

impl DomainEvent for Deposited {
    const EVENT_TYPES: &'static [EventType] = &[DEPOSITED];

    fn event_type(&self) -> EventType {
        DEPOSITED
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

/// Account `a`'s balance.
struct Balance {
    id: ProjectionId,
    scope: Tags,
}

impl Balance {
    fn new() -> Self {
        Self {
            id: ProjectionId::from_static("balances"),
            scope: Tags::empty(),
        }
    }
}

impl Projection for Balance {
    type Event = Deposited;
    type Store = CloudflareProjectionStore;
    type Error = CloudflareProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Deposited>,
        batch: &mut CloudflareBatch,
    ) -> Result<(), CloudflareProjectionStoreError> {
        credit(batch, event.into_event().0);
        Ok(())
    }
}

/// Both stores over one object.
fn both() -> (SqlStorage, CloudflareEventStore, CloudflareProjectionStore) {
    let (_host, sql, models) = open();
    let log = CloudflareEventStore::new(sql.clone());
    log.migrate().expect("the log's schema applies");
    (sql, log, models)
}

fn deposited(amount: i64) -> Event {
    let data = Deposited(amount).encode(&Json).expect("it encodes");
    Event::new(DEPOSITED, data).expect("a valid event")
}

/// The identity `log` mints events under.
fn identity(log: &CloudflareEventStore) -> StoreId {
    log.store_id().expect("the identity reads")
}

/// Runs the projection to the end of the log, two events to a commit.
async fn catch_up(log: &CloudflareEventStore, models: &CloudflareProjectionStore) -> Progressed {
    run_projection(
        Source::new(log, identity(log)),
        models,
        &mut Balance::new(),
        &Json,
        Chunk::of(NonZeroUsize::MIN.saturating_add(1)),
    )
    .await
    .expect("the runner reaches the end of the log")
}

/// The runner applies every event once, and a second run applies nothing.
///
/// Rejects a store that refuses a checkpoint position past 2^53 − 1, or rounds
/// one: the first stops the runner before it reads an event, and the second makes
/// the next run refuse its own log as another store's.
#[wasm_bindgen_test]
async fn the_runner_applies_each_event_once_over_two_runs() {
    let (sql, log, models) = both();
    // A log whose fingerprint the 2^53 range happens to hold, one in 1,024, would
    // prove nothing.
    let safe = u64::try_from(MAX_SAFE_POSITION).expect("the ceiling is positive");
    while SourceMark::of(identity(&log)).get() <= safe {
        log.remint_identity().expect("a new identity is minted");
    }
    let events: Vec<Event> = [7, 11, 13].map(deposited).into();
    let last = log.append(&events, None).await.expect("they land");

    let first = catch_up(&log, &models).await;

    assert_eq!(first.applied, 3);
    assert_eq!(first.through, Some(last));
    assert_eq!(balance(&sql), Some(31));

    let second = catch_up(&log, &models).await;

    assert_eq!(second.applied, 0, "a second run has nothing to apply");
    assert_eq!(balance(&sql), Some(31));
}

/// Rows committed beside the append are not applied again by the runner, when
/// both use the runner's name for the checkpoint.
///
/// The control is the mistake: under the projection's bare id the runner finds no
/// checkpoint and counts the deposit twice.
#[wasm_bindgen_test]
async fn the_runner_takes_over_from_a_commit_under_its_own_id() {
    let runners = checkpoint_id(&Balance::new()).expect("a valid checkpoint id");
    for (id, applied, expected) in [(runners, 0, 7), (Balance::new().id, 1, 14)] {
        let (sql, log, models) = both();
        let position = log.append_sync(&[deposited(7)], None).expect("it lands");
        let mut batch = models.batch();
        credit(&mut batch, 7);
        models
            .commit_sync(batch, &id, position, Authority::Live)
            .expect("the row commits");
        assert_eq!(
            models.checkpoint_sync(&id).expect("it reads"),
            Checkpoint::Live { through: position }
        );

        let run = catch_up(&log, &models).await;

        assert_eq!(run.applied, applied, "committed under {id}");
        assert_eq!(balance(&sql), Some(expected), "committed under {id}");
    }
}
