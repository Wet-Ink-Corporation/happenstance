//! What no conformance rule asks of this store: a new identity after a restore,
//! and a file with a row in it that no append could have written.

#![cfg(not(target_arch = "wasm32"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod log;
}

use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, Query, ReadOptions, StoreId, collect,
};
use happenstance_sqlite_wasm::{BrowserEventStore, BrowserEventStoreError};
use happenstance_testkit::Fixture;
use support::log::BrowserFixture;

#[cfg(test)]
fn event() -> Event {
    Event::new("Sold", &b"{}"[..]).expect("a valid event")
}

/// The store each event in the log was first written to.
#[cfg(test)]
async fn origins(store: &BrowserEventStore) -> Vec<StoreId> {
    collect(store.read(&Query::all(), ReadOptions::new()))
        .await
        .expect("the log reads")
        .iter()
        .map(|event| event.id.store())
        .collect()
}

/// Rejects a store that keeps its identity in the handle. The second handle was
/// open before the change, and has to use the new identity from its next append.
#[tokio::test]
async fn a_new_identity_reaches_a_handle_that_was_already_open() {
    let fixture = BrowserFixture::new();
    let (restored, already_open) = (fixture.connect().await, fixture.connect().await);
    let old = restored.store_id().expect("it reads");
    restored.append(&[event()], None).await.expect("it lands");

    let new = restored.remint_identity().expect("it is replaced");
    already_open
        .append(&[event()], None)
        .await
        .expect("it lands");

    assert_ne!(old, new);
    assert_eq!(already_open.store_id().expect("it reads"), new);
    assert_eq!(origins(&already_open).await, [old, new]);
}

/// Rejects a store that starts every search at position 1 and says nothing of a
/// row below it. The condition here is broken by that row alone.
#[tokio::test]
async fn an_event_below_the_first_position_is_an_error_and_not_passed_over() {
    let fixture = BrowserFixture::new();
    let store = fixture.connect().await;
    store.append(&[event()], None).await.expect("it lands");
    fixture
        .raw()
        .execute("UPDATE event SET position = -5", [])
        .expect("the row is changed");

    let read = collect(store.read(&Query::all(), ReadOptions::new())).await;
    let appended = store
        .append(&[event()], Some(&AppendCondition::new(Query::all())))
        .await;

    assert!(matches!(
        read,
        Err(BrowserEventStoreError::InvalidPosition(-5))
    ));
    assert!(matches!(
        appended,
        Err(AppendError::Store(BrowserEventStoreError::InvalidPosition(
            -5
        )))
    ));
}
