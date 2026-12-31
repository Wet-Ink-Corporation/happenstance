//! `append_sync` inside the caller's own `transactionSync`, against the Node
//! shim's model of the primitive.
//!
//! The caller's side is `worker::Storage::transaction_sync`, the published call
//! an application makes, and not this crate's private wrapper. The same rule
//! runs over the real primitive in `harness/workerd`, together with the wrong
//! implementation it rejects.

use happenstance_core::{AppendCondition, AppendError, Event, EventStore, Query, QueryItem};
use happenstance_core::{SequencePosition, Tags};
use wasm_bindgen_test::wasm_bindgen_test;
use worker::{Error, State, Storage};

use crate::event_store::{CloudflareEventStore, transaction_model};
use crate::host::{DurableObjectHost, arm_throw, statements};
use crate::sql_storage::{SqlStorage, SqlValue};

/// What a callback fails with after its append succeeded.
const CHANGED_ITS_MIND: &str = "the application changed its mind";

/// A migrated store, the object's storage, and a table of the application's own
/// holding one balance of zero.
fn open() -> (SqlStorage, CloudflareEventStore, Storage) {
    let host = DurableObjectHost::new();
    transaction_model::install(&host).expect("the model installs on the shim");
    let sql = host.storage();
    let store = CloudflareEventStore::new(sql.clone());
    store.migrate().expect("the schema applies");
    sql.exec("CREATE TABLE account (balance INTEGER NOT NULL)", &[])
        .expect("the application's table applies");
    sql.exec("INSERT INTO account VALUES (0)", &[])
        .expect("the balance row lands");
    let storage = State::from(host.object_state()).storage();
    (sql, store, storage)
}

/// One event of type `event_type`, carrying the tag `account:a`.
fn event(event_type: &str) -> Event {
    Event::new(event_type, "{}")
        .expect("a valid event type")
        .with_tags(Tags::from_pairs([("account", "a")]).expect("a valid tag"))
}

/// Refuses the append if any event of type `event_type` is in the log.
fn none_of(event_type: &str) -> AppendCondition {
    AppendCondition::new(Query::from_item(
        QueryItem::of_types([event_type]).expect("a valid query item"),
    ))
}

/// Adds `amount` to the application's balance.
fn credit(sql: &SqlStorage, amount: i64) -> Result<(), Error> {
    sql.exec(
        "UPDATE account SET balance = balance + ?",
        &[SqlValue::Integer(amount)],
    )
    .map(drop)
    .map_err(|error| Error::RustError(error.to_string()))
}

/// The one integer `statement` answers.
fn integer(sql: &SqlStorage, statement: &str) -> i64 {
    let mut cursor = sql.exec(statement, &[]).expect("the oracle reads");
    let row = cursor.next_row().expect("one row").expect("it decodes");
    match row.values() {
        [SqlValue::Integer(value)] => *value,
        other => panic!("`{statement}` answered {other:?}"),
    }
}

/// Rows in `event`, rows in `event_tag`, and the balance.
fn held(sql: &SqlStorage) -> (i64, i64, i64) {
    (
        integer(sql, "SELECT count(*) FROM event"),
        integer(sql, "SELECT count(*) FROM event_tag"),
        integer(sql, "SELECT balance FROM account"),
    )
}

/// The storage error a callback returns, carrying an append's refusal.
fn refused(error: impl core::fmt::Display) -> Error {
    Error::RustError(error.to_string())
}

/// The events and the application's row commit together.
#[wasm_bindgen_test]
async fn the_events_and_the_callers_row_commit_together() {
    let (sql, store, storage) = open();

    let position = storage
        .transaction_sync(|| {
            let position = store
                .append_sync(&[event("Deposited"), event("Deposited")], None)
                .map_err(refused)?;
            credit(&sql, 7)?;
            Ok(position)
        })
        .expect("the transaction commits");

    assert_eq!(held(&sql), (2, 2, 7));
    assert_eq!(store.head().await.expect("head reads"), Some(position));
}

/// An error after the append removes the events, their tag rows and the
/// position counter, and leaves every handle usable.
///
/// Rejects an `append_sync` that defers its write past the callback, and one
/// that keeps the next position in the handle, where a rollback cannot reach it.
#[wasm_bindgen_test]
async fn an_error_later_in_the_transaction_removes_the_events() {
    let (sql, store, storage) = open();
    let other = CloudflareEventStore::new(sql.clone());
    let kept = store
        .append(&[event("Opened")], None)
        .await
        .expect("the control lands");
    let before = held(&sql);

    let mut lost: Option<SequencePosition> = None;
    let error = storage
        .transaction_sync(|| -> Result<(), Error> {
            lost = Some(
                store
                    .append_sync(&[event("Deposited"), event("Deposited")], None)
                    .map_err(refused)?,
            );
            credit(&sql, 7)?;
            Err(Error::RustError(CHANGED_ITS_MIND.to_owned()))
        })
        .expect_err("the callback's error comes back");

    assert!(error.to_string().contains(CHANGED_ITS_MIND), "{error}");
    let lost = lost.expect("the control: the append itself succeeded");
    assert!(lost > kept);
    assert_eq!(held(&sql), before, "every row of the transaction is gone");
    assert_eq!(store.head().await.expect("head reads"), Some(kept));

    // Usable, through the same handle, and under a condition the lost events
    // would have violated. `lost` was the second of two positions, so a counter
    // that had not rolled back would have gone past it.
    let next = store
        .append(&[event("Deposited")], Some(&none_of("Deposited")))
        .await
        .expect("nothing the transaction wrote is counted");
    assert!(next > kept);
    assert!(next <= lost, "{next} is past {lost}: the counter was kept");

    // And through a handle opened before the transaction.
    let after = other
        .append(&[event("Withdrawn")], None)
        .await
        .expect("the other handle appends");
    assert!(after > next);
    assert_eq!(held(&sql), (3, 3, 0));
}

/// The condition is evaluated inside the transaction: it refuses with the port's
/// own error, and it sees what the transaction has already appended.
#[wasm_bindgen_test]
fn the_condition_sees_events_the_same_transaction_appended() {
    let (sql, store, storage) = open();

    let mut violated = false;
    storage
        .transaction_sync(|| {
            store
                .append_sync(&[event("Opened")], Some(&none_of("Opened")))
                .map_err(refused)?;
            store
                .append_sync(&[event("Opened")], Some(&none_of("Opened")))
                .map(drop)
                .map_err(|error| {
                    violated = matches!(error, AppendError::ConditionViolated(_));
                    refused(error)
                })
        })
        .expect_err("the second append's refusal ends the transaction");

    assert!(violated, "the second append met the first");
    assert_eq!(held(&sql), (0, 0, 0));
}

/// A callback that ignores the append's error and commits keeps its own row and
/// none of the batch (ES-18), although the failure came after the first row.
#[wasm_bindgen_test]
async fn a_swallowed_failure_commits_none_of_the_batch() {
    let (sql, store, storage) = open();
    arm_throw(&sql, "INSERT INTO event_tag", "disk I/O error");

    let mut failed = false;
    storage
        .transaction_sync(|| {
            failed = store
                .append_sync(&[event("Deposited"), event("Deposited")], None)
                .is_err();
            credit(&sql, 7)
        })
        .expect("the caller chose to commit");

    assert!(failed, "the control: the append failed part way");
    assert_eq!(held(&sql), (0, 0, 7));
    assert_eq!(store.head().await.expect("head reads"), None);
}

/// The transaction is the caller's: `append_sync` opens none, and issues none of
/// the control statements a Durable Object's `exec` refuses.
#[wasm_bindgen_test]
fn append_sync_opens_no_transaction_of_its_own() {
    let host = DurableObjectHost::new();
    transaction_model::install(&host).expect("the model installs on the shim");
    let sql = host.storage();
    let store = CloudflareEventStore::new(sql.clone());
    store.migrate().expect("the schema applies");

    store
        .append_sync(&[event("Opened")], Some(&none_of("Opened")))
        .expect("an append outside any transaction lands");

    assert_eq!(
        transaction_model::calls(&host).expect("the model counts"),
        0
    );
    // Any spelling of transaction control, not only the model's own three: the
    // shim's `exec` accepts them all and `workerd`'s refuses them all.
    for statement in statements(&sql) {
        assert!(
            !is_transaction_control(&statement),
            "append_sync issued transaction control: {statement}"
        );
    }
    // The control: the check recognises the statements the model issues.
    assert!(
        transaction_model::STATEMENTS
            .into_iter()
            .all(is_transaction_control)
    );
}

/// Whether `statement` opens, closes or undoes a transaction.
fn is_transaction_control(statement: &str) -> bool {
    let upper = statement.trim_start().to_ascii_uppercase();
    ["BEGIN", "COMMIT", "END", "SAVEPOINT", "RELEASE", "ROLLBACK"]
        .iter()
        .any(|control| upper.starts_with(control))
}

/// The refusals `append` makes before any SQL are made here too.
#[wasm_bindgen_test]
fn an_empty_batch_is_refused() {
    let (_sql, store, _storage) = open();
    assert!(matches!(
        store.append_sync(&[], None),
        Err(AppendError::NoEvents)
    ));
}
