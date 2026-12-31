//! Reads longer than one page.
//!
//! The conformance rules read a few events each, and a page holds 512 events or
//! 8 MiB. So nothing in the suite reaches a page's edge.

#![cfg(not(target_arch = "wasm32"))]

use happenstance_core::{
    Event, EventStore, Query, QueryItem, ReadOptions, SequencedEvent, Tag, Tags, collect,
};
use happenstance_sqlite_wasm::BrowserEventStore;

const EVENTS: usize = 1_300;

/// A query item for one tag of its own, `n:0` to `n:1299`.
#[cfg(test)]
fn numbered(n: usize) -> QueryItem {
    QueryItem::tagged([tag(format!("n:{n}"))].into_iter().collect::<Tags>())
        .expect("an item with a tag")
}

#[cfg(test)]
fn tag(value: String) -> Tag {
    Tag::new(value).expect("a valid tag")
}

/// A log of `EVENTS` events, each with its number as its payload and its tag.
#[cfg(test)]
async fn long_log() -> BrowserEventStore {
    let store = BrowserEventStore::open_in_memory().expect("the store opens");
    let events: Vec<Event> = (0..EVENTS)
        .map(|n| {
            Event::new("Counted", n.to_string())
                .expect("a valid event type")
                .with_tags(
                    [tag(format!("n:{n}")), tag("all:yes".to_owned())]
                        .into_iter()
                        .collect(),
                )
        })
        .collect();
    for batch in events.chunks(BrowserEventStore::MAX_EVENTS_PER_BATCH) {
        store.append(batch, None).await.expect("the batch lands");
    }
    store
}

/// The numbers a read returned, in the order it returned them.
#[cfg(test)]
fn numbers(read: &[SequencedEvent]) -> Vec<usize> {
    read.iter()
        .map(|event| {
            core::str::from_utf8(event.event.data())
                .expect("the payload is text")
                .parse()
                .expect("the payload is a number")
        })
        .collect()
}

/// Rejects a store that repeats or drops the event at a page's edge, one that
/// returns the rest of a page past the caller's limit, and one that hands out
/// a statement's rows before another statement's lower ones. A query of 1,300
/// items needs four statements.
#[tokio::test]
async fn a_long_read_returns_every_event_once_and_in_order() {
    let store = long_log().await;
    let one_statement = Query::from_item(
        QueryItem::tagged([tag("all:yes".to_owned())].into_iter().collect::<Tags>())
            .expect("an item with a tag"),
    );
    // Highest number first, so that the first statement has the last events.
    let four_statements =
        Query::from_items((0..EVENTS).rev().map(numbered)).expect("a query with items");

    for query in [Query::all(), one_statement, four_statements] {
        for limit in [
            None,
            Some(511),
            Some(512),
            Some(513),
            Some(1_024),
            Some(5_000),
        ] {
            for backwards in [false, true] {
                let mut options = ReadOptions::new();
                options.limit = limit;
                options.backwards = backwards;

                let read = collect(store.read(&query, options))
                    .await
                    .expect("the read succeeds");

                let mut expected: Vec<usize> = (0..EVENTS).collect();
                if backwards {
                    expected.reverse();
                }
                expected.truncate(limit.unwrap_or(EVENTS));
                assert_eq!(
                    numbers(&read),
                    expected,
                    "limit {limit:?}, backwards {backwards}"
                );
            }
        }
    }
}

/// Rejects a page cut short by its size that then counts as the last one.
#[tokio::test]
async fn a_read_of_large_events_returns_them_all() {
    let store = BrowserEventStore::open_in_memory().expect("the store opens");
    let payload = vec![7; BrowserEventStore::MAX_EVENT_DATA_LEN];
    for n in 0..20 {
        let event = Event::new("Large", payload.clone())
            .expect("a valid event type")
            .with_tags([tag(format!("n:{n}"))].into_iter().collect());
        store.append(&[event], None).await.expect("it lands");
    }
    // Three statements of 400 items or fewer. The first has the odd events and
    // the last the even ones, so neither's rows are in order without the other's.
    let odd = (0..500).map(|n| numbered(2 * n + 1));
    let even = (0..500).map(|n| numbered(2 * n));
    let split = Query::from_items(odd.chain(even)).expect("a query with items");

    for query in [Query::all(), split] {
        for backwards in [false, true] {
            let mut options = ReadOptions::new();
            options.backwards = backwards;

            let mut read = collect(store.read(&query, options))
                .await
                .expect("the read succeeds");

            if backwards {
                read.reverse();
            }
            assert_eq!(read.len(), 20);
            assert!(read.is_sorted_by_key(|event| event.position));
        }
    }
}
