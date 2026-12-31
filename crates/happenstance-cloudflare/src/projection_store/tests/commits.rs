//! What `commit`, `reset` and `rollback` refuse and leave behind, where the
//! conformance suite cannot see it.

use wasm_bindgen_test::wasm_bindgen_test;

use super::{
    Authority, Checkpoint, CloudflareProjectionStoreError, CommitError, ProjectionStore,
    ResetError, SequencePosition, SqlValue, at, balance, connect, credit, id, live, open,
};
use crate::event_store::MAX_SAFE_POSITION;
use crate::host::{arm_throw, statements};

/// A checkpoint that fails to write takes the batch's rows with it.
///
/// Rejects a store that runs the batch outside the transaction, or trusts the
/// request to roll back: on this runtime a caught error commits what came before
/// it.
#[wasm_bindgen_test]
fn a_failed_checkpoint_write_takes_the_rows_with_it() {
    let (_host, sql, store) = open();
    arm_throw(&sql, "INSERT INTO projection_checkpoint", "disk I/O error");
    let mut batch = store.batch();
    credit(&mut batch, 7);

    let failed = store.commit_sync(batch, &id(), at(1), Authority::Live);

    assert!(matches!(failed, Err(CommitError::Store(_))), "{failed:?}");
    assert_eq!(balance(&sql), None);
    assert_eq!(
        store.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::NeverRun
    );
}

/// A clone is the same store and takes its origin's batch. A second store over
/// the same object is another one, and every method that takes a batch refuses
/// it without issuing a statement.
#[wasm_bindgen_test]
async fn a_batch_belongs_to_the_store_that_began_it_and_its_clones() {
    let (host, sql, store) = open();
    let other = connect(&host);
    let before = statements(&sql).len();

    let mut batch = other.batch();
    credit(&mut batch, 7);
    assert!(matches!(
        store.commit(batch, &id(), at(1), Authority::Live).await,
        Err(CommitError::ForeignBatch)
    ));
    assert!(matches!(
        store.reset(other.batch(), &id()).await,
        Err(ResetError::ForeignBatch)
    ));
    assert!(matches!(
        store.rollback(other.batch()).await,
        Err(CloudflareProjectionStoreError::ForeignBatch)
    ));
    assert_eq!(statements(&sql).len(), before, "no statement was issued");

    let mut batch = store.batch();
    credit(&mut batch, 7);
    store
        .clone()
        .commit(batch, &id(), at(1), Authority::Live)
        .await
        .expect("a clone takes its origin's batch");
    assert_eq!(balance(&sql), Some(7));
}

/// Every position reads back as it was committed, past the 2^53 − 1 a JavaScript
/// number holds exactly, and each still compares with its neighbour.
///
/// Rejects a store that binds a position as a number, which rounds the third one
/// here onto the second, and one that compares positions as text, which takes 10
/// after 9 for a step back.
#[wasm_bindgen_test]
fn a_position_past_the_safe_range_is_kept_exactly() {
    let (_host, _sql, store) = open();
    let safe = u64::try_from(MAX_SAFE_POSITION).expect("the ceiling is positive");
    let signed = i64::MAX.unsigned_abs();
    let mut previous = None;
    for position in [9, 10, safe + 1, safe + 2, signed, u64::MAX] {
        store
            .commit_sync(store.batch(), &id(), at(position), Authority::Live)
            .expect("a later position commits");
        assert_eq!(
            store.checkpoint_sync(&id()).expect("it reads"),
            live(position)
        );
        if let Some(earlier) = previous.replace(position) {
            let back = store.commit_sync(store.batch(), &id(), at(earlier), Authority::Live);
            assert!(
                matches!(back, Err(CommitError::CheckpointRegression { .. })),
                "{back:?}"
            );
        }
    }
}

/// A row this build cannot read is an error that carries what was stored, from
/// `checkpoint` and from the `commit` that would have overwritten it.
///
/// Rejects a store that reads an unknown authority as `Live`, or a corrupt
/// position as `NeverRun`, which would replay the log over a built read model.
#[wasm_bindgen_test]
fn an_unreadable_checkpoint_is_reported_not_guessed() {
    let (_host, sql, store) = open();
    let write = |position: &str, authority: &str| {
        sql.exec(
            "INSERT OR REPLACE INTO projection_checkpoint VALUES (?, ?, ?)",
            &[
                SqlValue::Text(id().as_str().to_owned()),
                SqlValue::Text(position.to_owned()),
                SqlValue::Text(authority.to_owned()),
            ],
        )
        .expect("the row is written by hand");
    };

    // The last is one past the largest position there is.
    for position in ["0", "-3", "soon", "18446744073709551616"] {
        write(position, "live");
        let read = store.checkpoint_sync(&id());
        assert!(
            matches!(
                &read,
                Err(CloudflareProjectionStoreError::StoredPosition { stored })
                    if *stored == SqlValue::Text(position.to_owned())
            ),
            "{read:?}"
        );
        let mut batch = store.batch();
        credit(&mut batch, 7);
        let commit = store.commit_sync(batch, &id(), SequencePosition::FIRST, Authority::Live);
        assert!(matches!(commit, Err(CommitError::Store(_))), "{commit:?}");
        assert_eq!(balance(&sql), None);
    }

    write("1", "provisional");
    let read = store.checkpoint_sync(&id());
    assert!(
        matches!(
            &read,
            Err(CloudflareProjectionStoreError::InvalidAuthority { stored })
                if *stored == SqlValue::Text("provisional".to_owned())
        ),
        "{read:?}"
    );
}

/// A refused reset runs none of its steps, lifting the mark lets the next one
/// through, and the mark says nothing about commits.
#[wasm_bindgen_test]
async fn protection_stops_a_reset_until_it_is_lifted() {
    let (host, sql, store) = open();
    let mut batch = store.batch();
    credit(&mut batch, 7);
    connect(&host)
        .protect_from_reset(&id())
        .expect("the mark is written");
    store
        .commit_sync(batch, &id(), at(1), Authority::Live)
        .expect("a protected projection still commits");

    let clear = || {
        let mut batch = store.batch();
        batch.push("DELETE FROM balance", []);
        batch
    };
    assert!(matches!(
        store.reset(clear(), &id()).await,
        Err(ResetError::Refused)
    ));
    assert_eq!(balance(&sql), Some(7));
    assert_eq!(store.checkpoint_sync(&id()).expect("it reads"), live(1));

    store.allow_reset(&id()).expect("the mark is lifted");
    assert!(!store.is_protected_from_reset(&id()).expect("it reads"));
    store.reset(clear(), &id()).await.expect("the reset lands");
    assert_eq!(balance(&sql), None);
    assert_eq!(
        store.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::NeverRun
    );
}
