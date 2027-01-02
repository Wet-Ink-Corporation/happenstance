//! The projection store against the Node shim's model of `transactionSync`.
//!
//! In `src/` rather than `tests/` because the model lives here. The suite runs
//! again on the real primitive, in `harness/workerd`.

use happenstance_core::{Authority, Checkpoint, CommitError, ProjectionId, ProjectionStore};
use happenstance_core::{ResetError, SequencePosition};

use super::{CloudflareBatch, CloudflareProjectionStore, CloudflareProjectionStoreError};
use crate::host::DurableObjectHost;
use crate::sql_storage::{SqlStorage, SqlValue};
use crate::transaction::model;

mod appended;
mod commits;
#[cfg(feature = "conformance")]
mod family;
mod runner;
mod schema;
mod steps;
mod with_the_append;

/// The projection every test here keeps.
const ID: &str = "balances";

/// A fresh object with the model installed, and nothing migrated.
fn object() -> (DurableObjectHost, SqlStorage) {
    let host = DurableObjectHost::new();
    model::install(&host).expect("the model installs on the shim");
    let sql = host.storage();
    (host, sql)
}

/// A migrated store over a fresh object, with a `balance` table of the
/// application's own.
fn open() -> (DurableObjectHost, SqlStorage, CloudflareProjectionStore) {
    let (host, sql) = object();
    let store = connect(&host);
    store.migrate().expect("the schema applies");
    sql.exec(
        "CREATE TABLE balance (account TEXT PRIMARY KEY, amount INTEGER NOT NULL)",
        &[],
    )
    .expect("the read model's table applies");
    (host, sql, store)
}

/// One more store over `host`'s object, through the public constructor.
fn connect(host: &DurableObjectHost) -> CloudflareProjectionStore {
    CloudflareProjectionStore::from_object_state(&host.object_state())
        .expect("the model's transactionSync is installed")
}

/// [`ID`], validated.
fn id() -> ProjectionId {
    ProjectionId::new(ID).expect("a valid projection id")
}

/// The position `n`.
fn at(n: u64) -> SequencePosition {
    SequencePosition::new(n).expect("a position above zero")
}

/// A checkpoint whose rows are authoritative through `n`.
fn live(n: u64) -> Checkpoint {
    Checkpoint::Live { through: at(n) }
}

/// Queues a statement that adds `amount` to account `a`.
fn credit(batch: &mut CloudflareBatch, amount: i64) {
    batch.push(
        "INSERT INTO balance (account, amount) VALUES ('a', ?1) \
         ON CONFLICT (account) DO UPDATE SET amount = amount + excluded.amount",
        [SqlValue::Integer(amount)],
    );
}

/// Account `a`'s committed balance.
fn balance(sql: &SqlStorage) -> Option<i64> {
    let mut rows = sql
        .exec("SELECT amount FROM balance WHERE account = 'a'", &[])
        .expect("the oracle reads");
    rows.next_row()
        .map(|row| match row.expect("the row decodes").values() {
            [SqlValue::Integer(amount)] => *amount,
            other => panic!("not a balance: {other:?}"),
        })
}
