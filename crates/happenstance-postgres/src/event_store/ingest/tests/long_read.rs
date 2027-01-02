//! A read longer than one page (#601): what it answers while the log grows, and
//! what it holds while its caller is slow.
//!
//! Beside the ingest port's tests for the live server and the fresh schema they
//! already have. Nothing here ingests.

use std::future::poll_fn;
use std::pin::Pin;

use futures_core::Stream as _;
use happenstance_core::bytes::Bytes;
use happenstance_core::{Event, Query, ReadOptions, SequencePosition, SequencedEvent};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use super::settle::settle;
use super::{append, event, live_store, log};
use crate::event_store::PostgresEventStore;
use crate::read_stream::{PAGE_BYTES, PAGE_ROWS, PgReadStream};

/// The stream's next event, or `None` at its end.
async fn next(stream: &mut PgReadStream) -> Option<SequencedEvent> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx))
        .await
        .map(|event| event.expect("a page of a reachable store reads"))
}

/// The positions the rest of `stream` yields.
async fn rest(stream: &mut PgReadStream) -> Vec<SequencePosition> {
    let mut positions = Vec::new();
    while let Some(event) = next(stream).await {
        positions.push(event.position);
    }
    positions
}

/// A store holding `length` small events, and their positions in order.
async fn log_of(length: usize) -> (PostgresEventStore, Vec<SequencePosition>) {
    let store = live_store().await;
    let events: Vec<Event> = vec![event("Common", "common"); length];
    for batch in events.chunks(PostgresEventStore::MAX_EVENTS_PER_BATCH) {
        append(&store, batch).await;
    }
    let positions: Vec<_> = log(&store).await.iter().map(|e| e.position).collect();
    assert_eq!(positions.len(), length, "every event is read, each once");
    (store, positions)
}

/// A read of several pages answers the log as its first page found it, and
/// each event once, however its options cut it.
///
/// Rejects a read that asks for its frontier again on each page, which grows
/// under its caller; one that continues from the wrong end reading backwards;
/// and one that counts its limit afresh on every page.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_long_read_answers_the_log_its_first_page_found() {
    let (store, mut positions) = log_of(2 * PAGE_ROWS + 300).await;
    let last = positions.len() - 1;

    for backwards in [false, true] {
        for limit in [
            None,
            Some(PAGE_ROWS),
            Some(PAGE_ROWS + 1),
            Some(2 * PAGE_ROWS),
            Some(2 * PAGE_ROWS + 7),
        ] {
            for bounds in [None, Some((10, last - 10))] {
                let mut expected = positions.clone();
                let mut options = ReadOptions::new();
                if backwards {
                    options = options.backwards();
                }
                if let Some(limit) = limit {
                    options = options.limit(limit);
                }
                if let Some((low, high)) = bounds {
                    let ends = (positions[low], positions[high]);
                    let (from, to) = if backwards { (ends.1, ends.0) } else { ends };
                    options = options.from(from).to(to);
                    expected = positions[low..=high].to_vec();
                }
                if backwards {
                    expected.reverse();
                }
                expected.truncate(limit.unwrap_or(usize::MAX));

                settle(store.pool()).await;
                let mut stream = store.read_stream(&Query::all(), options);
                let first = next(&mut stream).await.expect("the log is not empty");
                let late = append(&store, &[event("Late", "late")]).await;
                let mut read = vec![first.position];
                read.extend(rest(&mut stream).await);

                assert!(
                    read == expected,
                    "a read with {options:?} answered {} events, from {:?} to {:?}, \
                     and the log it started on has {}, from {:?} to {:?}",
                    read.len(),
                    read.first(),
                    read.last(),
                    expected.len(),
                    expected.first(),
                    expected.last(),
                );
                // The next read may see it, so the next expectation counts it.
                positions.push(late);
            }
        }
    }
}

/// A caller part-way through a read holds no connection and no transaction.
///
/// Rejects a cursor, whose transaction keeps its connection until the stream
/// ends: with a pool of one the append below waits for it and times out, and
/// the server holds back `VACUUM` for as long as the caller takes.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_read_holds_nothing_on_the_server_between_pages() {
    let (store, positions) = log_of(PAGE_ROWS + 1).await;
    let watcher = store.pool().clone();
    let one = pool_of_one(&watcher).await;
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&one)
        .await
        .expect("a reachable server has a backend");
    let slow = PostgresEventStore::new(one);

    let mut stream = slow.read_stream(&Query::all(), ReadOptions::new());
    next(&mut stream).await.expect("the log is not empty");

    let state: String = sqlx::query_scalar("SELECT state FROM pg_stat_activity WHERE pid = $1")
        .bind(backend)
        .fetch_one(&watcher)
        .await
        .expect("the backend is still connected");
    assert_eq!(state, "idle", "no transaction is open between two pages");
    append(&slow, &[event("Late", "late")]).await;

    let left = rest(&mut stream).await;
    assert_eq!(left, positions[1..], "and the read goes on where it was");
}

/// A pool that opens one connection, onto the schema `pool` is on.
async fn pool_of_one(pool: &PgPool) -> PgPool {
    let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(pool)
        .await
        .expect("a fixture's connection is on its schema");
    let options = pool.connect_options().as_ref().clone();
    PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect_with(options.options([("search_path", schema)]))
        .await
        .expect("the server takes one more connection")
}

/// A page holds [`PAGE_BYTES`] of events and no more, and an event larger than
/// that is a page of its own.
///
/// Rejects a page counted in events alone, which holds a gigabyte of the
/// largest ones; and one whose bound leaves out an event that can never fit,
/// so the read ends there or never does.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_page_is_bounded_in_bytes() {
    let store = live_store().await;
    let largest = PostgresEventStore::MAX_EVENT_DATA_LEN;
    let large = Event::new("Large", vec![7_u8; largest]).expect("a valid type");
    for _ in 0..12 {
        append(&store, std::slice::from_ref(&large)).await;
    }
    let small = event("Small", "small");
    let huge = small.clone().with_metadata(vec![7_u8; PAGE_BYTES + 1]);
    append(&store, &[small.clone(), huge, small]).await;

    settle(store.pool()).await;
    let mut stream = store.read_stream(&Query::all(), ReadOptions::new());
    let mut read = 0;
    while let Some(event) = next(&mut stream).await {
        read += 1;
        let metadata = event.event.metadata().map_or(0, Bytes::len);
        let held = event.event.data().len() + metadata + stream.held_bytes();
        assert!(
            held <= PAGE_BYTES || metadata > PAGE_BYTES && stream.held_bytes() == 0,
            "event {read} is one of a page of at least {held} bytes"
        );
    }
    assert_eq!(read, 15, "every event is read, each once");
}
