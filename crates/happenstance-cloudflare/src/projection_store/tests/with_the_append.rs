//! An append and its projection in one transaction of the caller's own, over the
//! shim's model. `harness/workerd` runs the same sequence on the real primitive,
//! where the nesting is `workerd`'s and not a savepoint of ours.

use happenstance_core::Event;
use wasm_bindgen_test::wasm_bindgen_test;
use worker::{Error, State, Storage};

use super::{
    Authority, Checkpoint, CloudflareProjectionStore, SqlStorage, at, balance, credit, id, open,
};
use crate::event_store::CloudflareEventStore;

/// Both stores over one object, and the storage an application transacts on.
fn both() -> (
    SqlStorage,
    CloudflareEventStore,
    CloudflareProjectionStore,
    Storage,
) {
    let (host, sql, models) = open();
    let log = CloudflareEventStore::new(sql.clone());
    log.migrate().expect("the log's schema applies");
    let storage = State::from(host.object_state()).storage();
    (sql, log, models, storage)
}

/// An error as the one type `worker`'s transaction carries.
fn refused(error: impl core::fmt::Display) -> Error {
    Error::RustError(error.to_string())
}

/// Appends one event and projects it, in the transaction this is called from.
fn deposit(
    log: &CloudflareEventStore,
    models: &CloudflareProjectionStore,
    amount: i64,
) -> Result<(), Error> {
    let event = Event::new("Deposited", "{}").map_err(refused)?;
    let position = log.append_sync(&[event], None).map_err(refused)?;
    let mut batch = models.batch();
    credit(&mut batch, amount);
    models
        .commit_sync(batch, &id(), position, Authority::Live)
        .map_err(refused)
}

/// The event, the row and the checkpoint commit together, at one position.
#[wasm_bindgen_test]
fn the_event_its_row_and_the_checkpoint_commit_together() {
    let (sql, log, models, storage) = both();

    storage
        .transaction_sync(|| deposit(&log, &models, 7))
        .expect("the transaction commits");

    let head = log.head_sync().expect("head reads").expect("one event");
    assert_eq!(balance(&sql), Some(7));
    assert_eq!(
        models.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::Live { through: head }
    );
}

/// An error after both removes all three, and both stores still work.
///
/// Rejects a `commit_sync` whose nested transaction is durable before the outer
/// one: the checkpoint would point past the end of the log.
#[wasm_bindgen_test]
fn an_error_after_both_removes_all_three() {
    let (sql, log, models, storage) = both();

    storage
        .transaction_sync(|| -> Result<(), Error> {
            deposit(&log, &models, 7)?;
            Err(refused("the application changed its mind"))
        })
        .expect_err("the callback's error comes back");

    assert_eq!(log.head_sync().expect("head reads"), None);
    assert_eq!(balance(&sql), None);
    assert_eq!(
        models.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::NeverRun
    );
    storage
        .transaction_sync(|| deposit(&log, &models, 5))
        .expect("the next transaction commits");
    assert_eq!(balance(&sql), Some(5));
}

/// A failed `commit_sync` whose error the caller swallows undoes only itself: the
/// event stays, and the projection is behind rather than wrong.
#[wasm_bindgen_test]
fn a_swallowed_commit_failure_leaves_the_projection_behind_the_log() {
    let (sql, log, models, storage) = both();
    models
        .commit_sync(models.batch(), &id(), at(9), Authority::Live)
        .expect("a checkpoint past anything this log will hold");

    storage
        .transaction_sync(|| {
            deposit(&log, &models, 7).expect_err("the commit regresses the checkpoint");
            Ok(())
        })
        .expect("the caller chose to commit");

    assert!(log.head_sync().expect("head reads").is_some());
    assert_eq!(balance(&sql), None);
    assert_eq!(
        models.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::Live { through: at(9) }
    );
}
