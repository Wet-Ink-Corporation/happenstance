//! `happenstance::run_projection` over both stores, in one file.
//!
//! No conformance rule uses the two together, and an application always does.

#![cfg(not(target_arch = "wasm32"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
}

use core::num::NonZeroUsize;

use happenstance::bytes::Bytes;
use happenstance::{
    Chunk, Codec, CodecError, Delivered, DomainEvent, Json, Progressed, Projection, Source,
    run_projection,
};
use happenstance_core::{Event, EventStore, EventType, ProjectionId, Tags};
use happenstance_sqlite_wasm::{
    BrowserBatch, BrowserEventStore, BrowserProjectionStore, BrowserProjectionStoreError,
};
use rusqlite::types::Value;
use support::file::TestFile;

const DEPOSITED: EventType = EventType::from_static("Deposited");

/// An amount paid in.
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

/// The sum of every deposit. An event applied twice shows in it.
struct Balance {
    id: ProjectionId,
    scope: Tags,
}

impl Projection for Balance {
    type Event = Deposited;
    type Store = BrowserProjectionStore;
    type Error = BrowserProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Deposited>,
        batch: &mut BrowserBatch,
    ) -> Result<(), BrowserProjectionStoreError> {
        batch.push(
            "UPDATE balance SET total = total + ?1",
            [Value::Integer(event.into_event().0)],
        );
        Ok(())
    }
}

/// Opens both stores on the file, as an application does each time it starts,
/// adds the deposits to the log and brings the balance up to date.
#[cfg(test)]
async fn start(file: &TestFile, deposits: &[i64]) -> Progressed {
    let log = BrowserEventStore::new(file.connect()).expect("the log opens");
    let models = BrowserProjectionStore::new(file.connect()).expect("the read models open");
    let events: Vec<Event> = deposits
        .iter()
        .map(|amount| {
            let data = Deposited(*amount).encode(&Json).expect("it encodes");
            Event::new(DEPOSITED, data).expect("a valid event")
        })
        .collect();
    log.append(&events, None).await.expect("they land");

    run_projection(
        Source::new(&log, log.store_id().expect("the log has an identity")),
        &models,
        &mut Balance {
            id: ProjectionId::from_static("balance"),
            scope: Tags::empty(),
        },
        &Json,
        Chunk::of(NonZeroUsize::MIN.saturating_add(1)),
    )
    .await
    .expect("the projection reaches the end of the log")
}

/// Rejects a pair of stores that cannot share a file, and one that loses its
/// place between two openings and applies the first three deposits again.
#[tokio::test]
async fn a_projection_carries_on_where_it_stopped() {
    let file = TestFile::new();
    let models = BrowserProjectionStore::new(file.connect()).expect("the read models open");
    models
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE balance (total INTEGER NOT NULL); INSERT INTO balance VALUES (0);",
            )
        })
        .expect("the read model's table is created");
    let total = || {
        models
            .with_connection(|connection| {
                connection.query_row("SELECT total FROM balance", [], |row| row.get::<_, i64>(0))
            })
            .expect("the balance reads")
    };

    let first = start(&file, &[7, 11, 13]).await;
    assert_eq!((first.applied, total()), (3, 31));

    let second = start(&file, &[17]).await;
    assert_eq!((second.applied, total()), (1, 48));
}
