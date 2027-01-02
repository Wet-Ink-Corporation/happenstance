//! `read_sync` against the Node shim, inside and outside the caller's own
//! `transactionSync`. `harness/workerd` reads inside the real one.

use happenstance_core::{Event, EventStore, Query, QueryItem, ReadOptions, SequencePosition};
use happenstance_core::{SequencedEvent, Tags, collect};
use wasm_bindgen_test::wasm_bindgen_test;
use worker::{Error, State, Storage};

use crate::event_store::{CloudflareEventStore, CloudflareEventStoreError};
use crate::host::{DurableObjectHost, arm_throw};
use crate::transaction::model;

/// Small enough that a dozen events are several pages.
const PAGE: usize = 3;

/// A migrated store reading `PAGE` rows at a time, and the object's storage.
fn open() -> (CloudflareEventStore, Storage) {
    let host = DurableObjectHost::new();
    model::install(&host).expect("the model installs on the shim");
    let store = CloudflareEventStore::new(host.storage()).with_page_size(PAGE);
    store.migrate().expect("the schema applies");
    (store, State::from(host.object_state()).storage())
}

fn event(event_type: &str) -> Event {
    Event::new(event_type, "{}")
        .expect("a valid event type")
        .with_tags(Tags::from_pairs([("account", "a")]).expect("a valid tag"))
}

/// Appends one event of each type, each in an append of its own.
fn append_each(store: &CloudflareEventStore, types: &[&str]) -> Vec<SequencePosition> {
    types
        .iter()
        .map(|name| store.append_sync(&[event(name)], None).expect("it lands"))
        .collect()
}

fn of_type(event_type: &str) -> Query {
    Query::from_item(QueryItem::of_types([event_type]).expect("a valid query item"))
}

fn read_all(
    store: &CloudflareEventStore,
    query: &Query,
    options: ReadOptions,
) -> Result<Vec<SequencedEvent>, CloudflareEventStoreError> {
    store.read_sync(query, options).collect()
}

fn positions(events: &[SequencedEvent]) -> Vec<SequencePosition> {
    events.iter().map(|event| event.position).collect()
}

/// The iterator yields what the stream yields, whatever the options.
///
/// Rejects a second reader that drops a limit, a bound or the direction, or that
/// stops at the end of its first page.
#[wasm_bindgen_test]
async fn it_yields_what_read_yields() {
    let (store, _storage) = open();
    let types = ["Opened", "Deposited", "Deposited", "Withdrawn"].repeat(3);
    let at = append_each(&store, &types);
    let (third, tenth) = (at[2], at[9]);

    let whole = read_all(&store, &Query::all(), ReadOptions::new()).expect("it reads");
    assert_eq!(positions(&whole), at, "the control: every page was read");

    let options = [
        ReadOptions::new(),
        ReadOptions::new().backwards(),
        ReadOptions::new().limit(0),
        ReadOptions::new().limit(5),
        ReadOptions::new().backwards().limit(5),
        ReadOptions::new().from(third).to(tenth),
        ReadOptions::new().backwards().from(tenth).to(third),
    ];
    for query in [Query::all(), of_type("Deposited"), of_type("Closed")] {
        for options in options {
            let streamed = collect(store.read(&query, options))
                .await
                .expect("the stream reads");
            let iterated = read_all(&store, &query, options).expect("the iterator reads");
            assert_eq!(iterated, streamed, "{query:?} {options:?}");
        }
    }
}

/// Inside a transaction it sees what that transaction appended, and after a
/// rollback a new read does not.
#[wasm_bindgen_test]
fn it_sees_events_the_same_transaction_appended() {
    let (store, storage) = open();
    let before = append_each(&store, &["Opened"]);

    let mut seen = Vec::new();
    storage
        .transaction_sync(|| -> Result<(), Error> {
            let appended = append_each(&store, &["Deposited"]);
            let read = read_all(&store, &Query::all(), ReadOptions::new()).expect("it reads");
            seen = positions(&read);
            assert_eq!(seen, [before.as_slice(), &appended].concat());
            Err(Error::RustError("the application changed its mind".into()))
        })
        .expect_err("the callback's error comes back");

    assert_eq!(seen.len(), 2);
    let after = read_all(&store, &Query::all(), ReadOptions::new()).expect("it reads");
    assert_eq!(positions(&after), before);
}

/// An event appended while the iterator is half read is not in it (ES-11), even
/// though later pages are read after it lands.
///
/// Rejects an iterator that pages without the ceiling: a callback that appends
/// for each event it reads would never end.
#[wasm_bindgen_test]
fn an_append_made_while_it_is_half_read_is_not_in_it() {
    let (store, storage) = open();
    let before = append_each(&store, &["Opened"; 7]);

    let seen = storage
        .transaction_sync(|| -> Result<Vec<SequencePosition>, Error> {
            let mut seen = Vec::new();
            for found in store.read_sync(&Query::all(), ReadOptions::new()) {
                seen.push(found.expect("the row reads").position);
                append_each(&store, &["Copied"]);
                assert!(seen.len() <= before.len(), "it reads its own copies");
            }
            Ok(seen)
        })
        .expect("the transaction commits");

    assert_eq!(seen, before);
}

/// A failure is an item, it is the last, and the store still reads.
#[wasm_bindgen_test]
fn a_failure_is_the_last_item() {
    let (store, _storage) = open();
    append_each(&store, &["Opened"]);
    arm_throw(&store.sql, "SELECT max(position)", "disk I/O error");

    let mut rows = store.read_sync(&Query::all(), ReadOptions::new());

    assert!(matches!(
        rows.next(),
        Some(Err(CloudflareEventStoreError::Sql(_)))
    ));
    assert!(rows.next().is_none());
    assert!(rows.next().is_none());
}
