//! Every projection rule on the host over a file, and what no rule asks.

#![cfg(all(not(target_arch = "wasm32"), feature = "conformance"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod read_models;
}

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ProjectionProbe, ProjectionStore, ResetError,
    SequencePosition,
};
use happenstance_sqlite_wasm::BrowserProjectionStoreError;
use happenstance_testkit::ProjectionFixture;
use rusqlite::types::Value;
use support::read_models::ReadModelsFixture;

happenstance_testkit::projection_store_conformance!(ReadModelsFixture::new());

const LEDGER: ProjectionId = ProjectionId::from_static("ledger");

/// Rejects a store that lends its connection and does not look at it again. Its
/// next commit would fail, because SQLite does not begin a transaction inside
/// another.
#[tokio::test]
async fn a_transaction_left_open_is_undone_and_reported() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;
    let write = "BEGIN; INSERT INTO projection_probe (k, v) VALUES ('open', 1);";

    let left_open = store.with_connection(|connection| connection.execute_batch(write));
    assert!(matches!(
        left_open,
        Err(BrowserProjectionStoreError::TransactionLeftOpen)
    ));
    let failed = store.with_connection(|connection| {
        connection.execute_batch(write)?;
        connection.execute_batch("not SQL")
    });
    assert!(matches!(
        failed,
        Err(BrowserProjectionStoreError::Sqlite(_))
    ));

    assert_eq!(store.probe_read("open").await.expect("it reads"), None);
    let batch = store.begin().await.expect("a batch begins");
    store
        .commit(batch, &LEDGER, SequencePosition::FIRST, Authority::Live)
        .await
        .expect("the next commit is not affected");
}

/// Rejects a store that takes a batch from any handle of its type: each handle
/// here has a connection of its own, onto the same file. It rejects as well a
/// store that stamps each clone anew, which would refuse a batch of its own.
#[tokio::test]
async fn a_batch_goes_back_to_the_store_that_began_it() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;
    let other = fixture.connect().await;
    let begin = async || store.begin().await.expect("a batch begins");

    assert!(matches!(
        other
            .commit(
                begin().await,
                &LEDGER,
                SequencePosition::FIRST,
                Authority::Live
            )
            .await,
        Err(CommitError::ForeignBatch)
    ));
    assert!(matches!(
        other.reset(begin().await, &LEDGER).await,
        Err(ResetError::ForeignBatch)
    ));
    assert!(matches!(
        other.rollback(begin().await).await,
        Err(BrowserProjectionStoreError::ForeignBatch)
    ));

    store
        .clone()
        .commit(
            begin().await,
            &LEDGER,
            SequencePosition::FIRST,
            Authority::Live,
        )
        .await
        .expect("a clone is the same store");
}

/// Rejects a store that runs a statement with the values it has, or drops the
/// ones left over. A `DELETE` with a value missing would delete the wrong rows,
/// and the checkpoint would say it was right.
#[tokio::test]
async fn a_statement_with_the_wrong_number_of_values_writes_nothing() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;
    let mut batch = store.begin().await.expect("a batch begins");
    store
        .probe_write(&mut batch, "kept", 7)
        .await
        .expect("the row is queued");
    store
        .commit(batch, &LEDGER, SequencePosition::FIRST, Authority::Live)
        .await
        .expect("the row commits");
    let kept = || Value::Text("kept".to_owned());

    for (sql, values) in [
        (
            "DELETE FROM projection_probe WHERE k = ?1 OR k = ?2",
            vec![kept()],
        ),
        (
            "DELETE FROM projection_probe WHERE k = ?1",
            vec![kept(), kept()],
        ),
    ] {
        let mut batch = store.begin().await.expect("a batch begins");
        batch.push(sql, values.clone());
        let next = SequencePosition::new(2).expect("2 is a position");
        let committed = store.commit(batch, &LEDGER, next, Authority::Live).await;
        let mut batch = store.begin().await.expect("a batch begins");
        batch.push(sql, values);
        let reset = store.reset(batch, &LEDGER).await;

        assert!(matches!(
            committed,
            Err(CommitError::Store(BrowserProjectionStoreError::Sqlite(
                rusqlite::Error::InvalidParameterCount(..)
            )))
        ));
        assert!(matches!(
            reset,
            Err(ResetError::Store(BrowserProjectionStoreError::Sqlite(
                rusqlite::Error::InvalidParameterCount(..)
            )))
        ));
        assert_eq!(store.probe_read("kept").await.expect("it reads"), Some(7));
        assert_eq!(
            store.checkpoint(&LEDGER).await.expect("it reads"),
            Checkpoint::Live {
                through: SequencePosition::FIRST
            }
        );
    }
}

/// Rejects a store that runs whatever it is given. A `COMMIT` in the batch
/// would store its rows, and the commit would then answer with an error.
#[tokio::test]
async fn a_statement_that_cannot_write_fails_the_whole_commit() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;

    for sql in [
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT here",
        "SELECT k FROM projection_probe",
        "INSERT INTO projection_probe (k, v) VALUES ('tail', 1); COMMIT",
    ] {
        let mut batch = store.begin().await.expect("a batch begins");
        store
            .probe_write(&mut batch, "row", 7)
            .await
            .expect("the row is queued");
        batch.push(sql, []);
        let committed = store
            .commit(batch, &LEDGER, SequencePosition::FIRST, Authority::Live)
            .await;

        assert!(
            matches!(
                committed,
                Err(CommitError::Store(
                    BrowserProjectionStoreError::NotAWrite(_)
                        | BrowserProjectionStoreError::Sqlite(rusqlite::Error::MultipleStatement)
                ))
            ),
            "{sql}: {committed:?}"
        );
        assert_eq!(store.probe_read("row").await.expect("it reads"), None);
        assert_eq!(
            store.checkpoint(&LEDGER).await.expect("it reads"),
            Checkpoint::NeverRun
        );
    }
}

/// Two valid statements SQLite calls read-only when there is nothing for them to
/// do. The store cannot tell them from a `COMMIT`, so it refuses them, which is
/// why a schema change belongs in `with_connection`. The day SQLite answers
/// differently, the note on `BrowserBatch::push` has to change.
#[tokio::test]
async fn a_trigger_statement_with_nothing_to_do_is_refused_in_a_batch() {
    const CREATE: &str = "CREATE TRIGGER IF NOT EXISTS audit AFTER INSERT ON projection_probe \
                          BEGIN SELECT 1; END";
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;

    store
        .with_connection(|connection| connection.execute_batch(CREATE))
        .expect("it is created");

    for sql in [CREATE, "DROP TRIGGER IF EXISTS missing"] {
        let mut batch = store.begin().await.expect("a batch begins");
        batch.push(sql, []);
        let committed = store
            .commit(batch, &LEDGER, SequencePosition::FIRST, Authority::Live)
            .await;

        assert!(
            matches!(
                committed,
                Err(CommitError::Store(BrowserProjectionStoreError::NotAWrite(
                    _
                )))
            ),
            "{sql}: {committed:?}"
        );
        store
            .with_connection(|connection| connection.execute_batch(sql))
            .expect("it runs there");
    }
}

/// Rejects a store that guesses at a checkpoint it cannot read. `Live` for a
/// word it does not know would call an unfinished read model finished, and
/// `NeverRun` for a bad position would apply every event a second time.
#[tokio::test]
async fn a_checkpoint_it_cannot_read_is_an_error() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;
    let set = |position: i64, authority: &str| {
        fixture
            .file
            .connect()
            .execute(
                "INSERT OR REPLACE INTO projection_checkpoint VALUES ('ledger', ?, ?)",
                rusqlite::params![position, authority],
            )
            .expect("the row is written");
    };

    set(1, "paused");
    assert!(matches!(
        store.checkpoint(&LEDGER).await,
        Err(BrowserProjectionStoreError::InvalidAuthority(word)) if word == "paused"
    ));

    set(0, "live");
    assert!(matches!(
        store.checkpoint(&LEDGER).await,
        Err(BrowserProjectionStoreError::InvalidPosition(0))
    ));
}

/// Rejects a store in which a protection, once given, cannot be lifted, and one
/// that lifts every protection at once.
#[tokio::test]
async fn a_protection_is_lifted_for_one_projection() {
    let fixture = ReadModelsFixture::new();
    let store = fixture.connect().await;
    let orders = ProjectionId::from_static("orders");
    for id in [&LEDGER, &orders] {
        store.protect_from_reset(id).expect("it is protected");
    }

    store
        .allow_reset(&LEDGER)
        .expect("the protection is lifted");

    let begin = async || store.begin().await.expect("a batch begins");
    assert!(!store.is_protected_from_reset(&LEDGER).expect("it reads"));
    store
        .reset(begin().await, &LEDGER)
        .await
        .expect("it resets again");
    assert!(matches!(
        store.reset(begin().await, &orders).await,
        Err(ResetError::Refused)
    ));
}
