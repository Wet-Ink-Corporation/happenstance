//! The projection conformance suite, run against a real SQLite file.
//!
//! This target is the mount point for a suite this crate did not write:
//! `happenstance_testkit::projection_store_conformance!` expands to one
//! `#[tokio::test]` per rule, and every one of them drives
//! [`SqliteProjectionStore`] through the port and the probe rather than through
//! anything this crate could have arranged in its own favour.
//!
//! # Why the whole file is behind two features
//!
//! `conformance` is what compiles `impl ProjectionProbe for
//! SqliteProjectionStore` in `src/`, and [`ProjectionFixture::Store`] is bound on
//! that trait — so without it this file does not compile, and with a bare
//! `cargo test -p happenstance-sqlite` it must therefore not exist. The gate runs
//! `--all-features` (`xtask/src/affected.rs`, `xtask/src/main.rs`), which is what
//! makes the target actually run rather than quietly configure out.
//!
//! # What the fixture is made of, which is where two criteria are won or lost
//!
//! The rules cannot see either of these, and a wrong fixture passes every one of
//! them:
//!
//! * **One instance is one fresh temporary file**, so two instances share
//!   nothing. `commit_rejects_a_foreign_batch` wants two *isolated stores*, which
//!   is two `open()` calls on the fixture factory — not two handles.
//! * **Each `connect()` opens a real [`rusqlite::Connection`]** through
//!   `SqliteProjectionStore::open`, never an `Arc` clone of one in-process store.
//!   `MemoryProjectionFixture` is the shape to read and precisely the shape not
//!   to copy here (`crates/happenstance-testkit/src/fixtures.rs`), and
//!   `SqliteProjectionStore::open_in_memory` is the constructor that looks right
//!   and is not: a private in-memory database is per-*connection*, so the second
//!   `connect()` would open a second, empty database and every rule that reads
//!   back through a fresh handle would fail.
//!
//! # The four targeted tests beside the suite
//!
//! The borrowed suite cannot see an adapter-private failure mode, so four of them
//! are asserted here directly: a corrupt stored position, a corrupt stored
//! authority, a cloned store accepting its origin's batch, and two concurrent
//! opens of one path. They are **not** additions to the conformance suite, which
//! this project may not touch — they are this crate's own tests, in this crate's
//! own target.
//!
//! The protection from reset this fixture declares (`RESET_REFUSAL`) has its
//! adapter-private tests in a target of its own, `tests/reset_protection.rs`:
//! that the mark outlives every handle, is scoped to one id, guards `reset`
//! alone, can be lifted, and raises the schema marker only when a file first
//! carries one.

#![cfg(all(feature = "projection-store", feature = "conformance"))]
// The house style's test-module exception: a fixture that cannot connect is a
// broken test environment, and `expect` says so at the point it happens.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ProjectionProbe, ProjectionStore, ResetError,
    SequencePosition,
};
use happenstance_sqlite::projection_store::{
    SCHEMA_VERSION, SqliteProjectionStore, SqliteProjectionStoreError,
};
use happenstance_sqlite::rusqlite;
use happenstance_sqlite::rusqlite::types::Value;
use happenstance_testkit::{Capability, ProjectionFixture, Reopened};

/// One fixture instance is **one temporary SQLite file**; each `connect` is one
/// more real connection onto it; two instances share nothing.
#[derive(Debug)]
struct SqliteProjectionFixture {
    path: PathBuf,
    /// The handles this fixture has handed out, kept so that [`Drop`] can close
    /// them before the file is removed.
    ///
    /// A handle owns an `Arc` onto one `rusqlite::Connection`, so a clone parked
    /// here keeps that connection open after the rule has dropped its own — which
    /// is what makes the cleanup below able to unlink the file on a platform that
    /// refuses to unlink an open one.
    handles: Mutex<Vec<SqliteProjectionStore>>,
}

impl SqliteProjectionFixture {
    /// A fixture over a fresh temporary file that nothing else is using.
    ///
    /// A process-local ordinal plus the process id, the shape
    /// `tests/support/mod.rs` already uses: no new dependency, and no two
    /// instances in a run can collide on a path.
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "happenstance-sqlite-projection-{}-{ordinal}.db",
            std::process::id()
        ));
        // A leftover from a previous run would make "a fresh, isolated backing
        // store" a lie, which is the one promise the fixture contract makes.
        remove_database(&path);
        Self {
            path,
            handles: Mutex::new(Vec::new()),
        }
    }

    /// The file this fixture's stores are opened against.
    fn path(&self) -> &Path {
        &self.path
    }

    /// A connection onto this fixture's file that no store owns.
    ///
    /// How the targeted tests below corrupt a row or arm a fault: both are
    /// operations no conformant caller can reach through the port, which is the
    /// whole reason they need a connection of their own.
    fn raw_connection(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(&self.path)
            .expect("a broken test environment, not a non-conformant adapter")
    }
}

/// Removes a database and both write-ahead-log sidecars, ignoring absence.
fn remove_database(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut sidecar = path.to_path_buf().into_os_string();
        sidecar.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(sidecar));
    }
}

impl Drop for SqliteProjectionFixture {
    fn drop(&mut self) {
        if let Ok(mut handles) = self.handles.lock() {
            handles.clear();
        }
        remove_database(&self.path);
    }
}

impl ProjectionFixture for SqliteProjectionFixture {
    type Store = SqliteProjectionStore;

    /// A MUST, and this adapter meets it for real: a second `connect` is a
    /// second `rusqlite::Connection` onto the same file, not a refcount clone.
    /// PS-1's coupling is only observable from outside the connection that made
    /// the commit, and that is what this buys.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Supported, and the mechanism is the store's own, which CF-43 asks the
    /// fixture to state: `SqliteProjectionStore::protect_from_reset` writes the id
    /// into `projection_protection`, and `reset` reads that table inside its
    /// `BEGIN IMMEDIATE`, before any of the batch's statements, and answers
    /// `ResetError::Refused` having written nothing.
    ///
    /// This line declined until #118, arguing that a protected-projections table
    /// would put a domain policy into an adapter built to keep the domain out.
    /// The table holds a **mark**, not a policy: the domain still decides what to
    /// protect, by calling the method, and the adapter enforces the mark where
    /// every holder of the store meets it. That is PS-18's own division — the
    /// port supplies the mechanism, the domain decides what to protect — and the
    /// owner chose this adapter to carry it (D4, #118).
    const RESET_REFUSAL: Capability = Capability::SUPPORTED;

    /// Supported, and armed for real. This adapter can be made to fail a commit
    /// **between** the read-model writes and the checkpoint write, because both
    /// live in one SQLite transaction and a trigger can abort the second half.
    ///
    /// That is the only way PS-1's second conjunct is observable at all — nothing
    /// a caller holds can make a conformant `commit` fail — so declining here
    /// would have left `failed_commit_leaves_both_unchanged` a reported skip
    /// against the first adapter in this workspace able to answer it.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// Supported, and the medium is a real file: a SQLite database outlives
    /// every connection onto it, so discarding every handle and connecting
    /// again reads back exactly what was committed. The mechanism, which CF-17
    /// asks the fixture to state, is [`reopen`](ProjectionFixture::reopen)'s,
    /// and it is the event-store fixture's in `tests/support/mod.rs`.
    const REOPEN: Capability = Capability::SUPPORTED;

    /// One more real connection onto this fixture's file.
    ///
    /// Genuinely `async` work rather than a refcount bump: it opens a file,
    /// configures the connection and applies the checkpoint migration. It panics
    /// rather than returning a `Result`, per the trait — a fixture that cannot
    /// connect is a broken test environment, not a non-conformant adapter.
    async fn connect(&self) -> Self::Store {
        let store = SqliteProjectionStore::open(&self.path)
            .expect("a broken test environment, not a non-conformant adapter");
        self.handles
            .lock()
            .expect("the fixture's handle list was poisoned")
            .push(store.clone());
        store
    }

    /// Closes every connection this fixture opened, and leaves the file.
    ///
    /// Two steps, and only the first is the reopen:
    ///
    /// 1. **Every parked handle is dropped**, which closes its
    ///    `rusqlite::Connection`. The rule drops its own handle before calling
    ///    this, so afterwards nothing in the process holds the database open,
    ///    and the next `connect` starts from what is on disk.
    /// 2. **The write-ahead log is checkpointed and truncated.** This is
    ///    housekeeping, not part of the evidence: frames in the `-wal` sidecar
    ///    are already committed state, and a fresh connection would read them
    ///    either way. Folding them into the main file only tidies the sidecar,
    ///    so the reopen starts from one file.
    ///
    /// The file itself is never deleted or recreated: a reopen that did would
    /// make `committed_rows_and_checkpoint_survive_a_reopen` fail for the wrong
    /// reason, and one that recreated it *with* the rows would make it vacuous.
    async fn reopen(&self) -> Reopened {
        self.handles
            .lock()
            .expect("the fixture's handle list was poisoned")
            .clear();

        let connection = self.raw_connection();
        connection
            .pragma_update(None, "wal_checkpoint", "TRUNCATE")
            .expect("the write-ahead log could not be checkpointed");
        drop(connection);
        Reopened::Discarded
    }

    /// Arms a trigger that aborts the **checkpoint** half of the next commit.
    ///
    /// Installed through a connection of the fixture's own, exactly as
    /// `tests/append.rs::a_failure_mid_batch_leaves_nothing` installs the event
    /// store's: the injection belongs to the adapter, and this is the adapter's.
    /// `BEFORE INSERT` and `BEFORE UPDATE` are both armed because the checkpoint
    /// write is an upsert, so which of the two SQLite reaches depends on whether
    /// the projection has committed before.
    ///
    /// It stays armed for the life of this fixture instance. That is honest
    /// rather than convenient: the rule that arms it commits exactly once
    /// afterwards, and every rule gets its own fixture, so "fires once" and
    /// "fires from now on" are the same run.
    async fn arm_commit_fault(&self) {
        self.raw_connection()
            .execute_batch(
                "CREATE TRIGGER IF NOT EXISTS projection_commit_fault_insert
                 BEFORE INSERT ON projection_checkpoint
                 BEGIN SELECT RAISE(ABORT, 'the fixture armed a commit fault'); END;
                 CREATE TRIGGER IF NOT EXISTS projection_commit_fault_update
                 BEFORE UPDATE ON projection_checkpoint
                 BEGIN SELECT RAISE(ABORT, 'the fixture armed a commit fault'); END;",
            )
            .expect("a broken test environment, not a non-conformant adapter");
    }

    /// Protects `id` through a **fresh** handle, not the rule's writer.
    ///
    /// Deliberately: the rule resets through a handle it opened before this
    /// call, so the protection has to cross a connection to refuse it. A mark
    /// held per handle would pass a rule that protected and reset through one.
    async fn protect_from_reset(&self, id: &ProjectionId) {
        self.connect()
            .await
            .protect_from_reset(id)
            .await
            .expect("a broken test environment, not a non-conformant adapter");
    }
}

happenstance_testkit::projection_store_conformance!(SqliteProjectionFixture::new());

// -------------------------------------------------------------------------
// The adapter-private tests the borrowed suite cannot make
// -------------------------------------------------------------------------

/// The probe key these tests write through, distinct from every key the suite
/// uses so a leaked file could never make one of them pass.
const KEY: &str = "depot-99";

/// The value written under [`KEY`]. Not `0` or `1`: a store answering with a
/// default would pass a read-back asserting either.
const VALUE: u64 = 4_211;

/// Commits one probe row at `position`, failing the test with context on error.
async fn commit_one(store: &SqliteProjectionStore, id: &ProjectionId, position: SequencePosition) {
    let mut batch = store.begin().await.unwrap();
    store.probe_write(&mut batch, KEY, VALUE).await.unwrap();
    store
        .commit(batch, id, position, Authority::Live)
        .await
        .expect("the commit should succeed");
}

/// A statement whose values do not match its placeholders fails the commit, in
/// both directions, and moves nothing (ADR-0084).
///
/// A characterisation of the driver: `rusqlite`'s `execute` refuses both a
/// missing and a surplus value. Each leg holds a valid probe write and then a
/// `DELETE` aimed at the committed row, so a refactor onto an entry point that
/// binds what it has (`raw_bind_parameter`), ignores parameters
/// (`execute_batch`) or truncates surplus values would delete `KEY` or advance
/// the checkpoint, rather than fail quietly in a way that looks like a pass.
#[tokio::test]
async fn a_statement_with_the_wrong_parameter_count_fails_the_commit_and_moves_nothing() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_statement_with_the_wrong_parameter_count");
    commit_one(&store, &id, SequencePosition::FIRST).await;

    let legs: [(&str, &'static str, Vec<Value>); 2] = [
        (
            "too few",
            "DELETE FROM projection_probe WHERE k = ?1 OR k = ?2",
            vec![Value::Text(KEY.to_owned())],
        ),
        (
            "too many",
            "DELETE FROM projection_probe WHERE k = ?1",
            vec![
                Value::Text(KEY.to_owned()),
                Value::Text("unused".to_owned()),
            ],
        ),
    ];
    for (leg, sql, params) in legs {
        let mut batch = store.begin().await.unwrap();
        store.probe_write(&mut batch, "fresh", 7).await.unwrap();
        batch.push(sql, params);

        let refused = store
            .commit(
                batch,
                &id,
                SequencePosition::new(2).expect("2 is non-zero"),
                Authority::Live,
            )
            .await
            .expect_err("a parameter-count mismatch must fail the commit");

        assert!(
            matches!(
                refused,
                CommitError::Store(SqliteProjectionStoreError::Sqlite(
                    rusqlite::Error::InvalidParameterCount(..)
                ))
            ),
            "{leg}: {refused:?}"
        );
        assert_eq!(store.probe_read(KEY).await.unwrap(), Some(VALUE), "{leg}");
        assert_eq!(store.probe_read("fresh").await.unwrap(), None, "{leg}");
        assert_eq!(
            store.checkpoint(&id).await.unwrap(),
            Checkpoint::Live {
                through: SequencePosition::FIRST
            },
            "{leg}"
        );
    }
}

/// The reset half of the same promise: a reset batch whose statement's values
/// do not match its placeholders fails the reset and moves nothing (ADR-0084).
///
/// `reset` replays its batch through the same `apply` as `commit` today, which
/// is the only reason the rustdoc's "(and `reset`)" is true. A reset given its
/// own replay, onto an entry point that ignores parameters, would delete `KEY`
/// and leave the id at `NeverRun`; this leg refuses that.
#[tokio::test]
async fn a_statement_with_the_wrong_parameter_count_fails_the_reset_and_moves_nothing() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_reset_with_the_wrong_parameter_count");
    commit_one(&store, &id, SequencePosition::FIRST).await;

    let mut batch = store.begin().await.unwrap();
    batch.push(
        "DELETE FROM projection_probe WHERE k = ?1 OR k = ?2",
        [Value::Text(KEY.to_owned())],
    );

    let refused = store
        .reset(batch, &id)
        .await
        .expect_err("a parameter-count mismatch must fail the reset");

    assert!(
        matches!(
            refused,
            ResetError::Store(SqliteProjectionStoreError::Sqlite(
                rusqlite::Error::InvalidParameterCount(..)
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(store.probe_read(KEY).await.unwrap(), Some(VALUE));
    assert_eq!(
        store.checkpoint(&id).await.unwrap(),
        Checkpoint::Live {
            through: SequencePosition::FIRST
        }
    );
}

/// A batch that would end the store's transaction fails the commit and moves
/// nothing (#730).
///
/// Without the refusal, `COMMIT` stores the rows before it and then the
/// checkpoint, although the commit reports a failure. `ROLLBACK` is worse: the
/// rows are gone and the checkpoint moves past their events.
#[tokio::test]
async fn a_statement_that_ends_the_transaction_fails_the_commit_and_moves_nothing() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_statement_that_ends_the_transaction");
    commit_one(&store, &id, SequencePosition::FIRST).await;

    for ending in [
        "COMMIT",
        "commit transaction;",
        "END",
        "END TRANSACTION",
        " -- done\n /* really */ COMMIT",
        "/**/COMMIT",
        "\u{feff}COMMIT",
        " \x0bCOMMIT",
        ";COMMIT",
        "ROLLBACK",
        "ROLLBACK TRANSACTION",
    ] {
        let mut batch = store.begin().await.unwrap();
        store.probe_write(&mut batch, "fresh", 7).await.unwrap();
        batch.push(ending, []);
        store.probe_write(&mut batch, "later", 8).await.unwrap();

        let refused = store
            .commit(
                batch,
                &id,
                SequencePosition::new(2).expect("2 is non-zero"),
                Authority::Live,
            )
            .await
            .expect_err("a batch that ends the transaction must fail the commit");

        assert!(
            matches!(
                &refused,
                CommitError::Store(SqliteProjectionStoreError::EndsTransaction(sql))
                    if sql == ending
            ),
            "{ending:?}: {refused:?}"
        );
        assert_eq!(store.probe_read("fresh").await.unwrap(), None, "{ending:?}");
        assert_eq!(store.probe_read("later").await.unwrap(), None, "{ending:?}");
        assert_eq!(
            store.checkpoint(&id).await.unwrap(),
            Checkpoint::Live {
                through: SequencePosition::FIRST
            },
            "{ending:?}"
        );
    }
}

/// The reset half: a `COMMIT` after the deletes would empty the read model and
/// leave the checkpoint claiming it is complete.
#[tokio::test]
async fn a_statement_that_ends_the_transaction_fails_the_reset_and_moves_nothing() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_reset_that_ends_the_transaction");
    commit_one(&store, &id, SequencePosition::FIRST).await;

    for ending in ["COMMIT", "ROLLBACK"] {
        let mut batch = store.begin().await.unwrap();
        store.probe_delete_all(&mut batch).await.unwrap();
        batch.push(ending, []);

        let refused = store
            .reset(batch, &id)
            .await
            .expect_err("a batch that ends the transaction must fail the reset");

        assert!(
            matches!(
                &refused,
                ResetError::Store(SqliteProjectionStoreError::EndsTransaction(_))
            ),
            "{ending}: {refused:?}"
        );
        assert_eq!(store.probe_read(KEY).await.unwrap(), Some(VALUE));
        assert_eq!(
            store.checkpoint(&id).await.unwrap(),
            Checkpoint::Live {
                through: SequencePosition::FIRST
            }
        );
    }
}

/// What a batch could hold before the refusal, it still can: a savepoint and
/// the rollback to it, a setting for this transaction, and a query with no rows.
#[tokio::test]
async fn statements_that_leave_the_transaction_open_still_commit() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("statements_that_leave_the_transaction_open");

    let mut batch = store.begin().await.unwrap();
    batch.push("PRAGMA defer_foreign_keys = ON", []);
    batch.push("SELECT 1 WHERE 0", []);
    batch.push("SAVEPOINT attempt", []);
    store.probe_write(&mut batch, "undone", 7).await.unwrap();
    batch.push("ROLLBACK TO attempt", []);
    batch.push("RELEASE attempt", []);
    store.probe_write(&mut batch, KEY, VALUE).await.unwrap();
    store
        .commit(batch, &id, SequencePosition::FIRST, Authority::Live)
        .await
        .expect("nothing here ends the store's transaction");

    assert_eq!(store.probe_read(KEY).await.unwrap(), Some(VALUE));
    assert_eq!(store.probe_read("undone").await.unwrap(), None);
}

/// The suite runs against a **file**, and a second `connect` is a second
/// connection onto it.
///
/// AC-001 and AC-002. Neither is visible to any rule: a fixture whose `connect`
/// cloned one in-process handle passes every one of them, and so does a fixture
/// over `open_in_memory` right up until a rule reads back through a fresh handle.
#[tokio::test]
async fn the_fixture_backs_the_suite_with_a_real_file_and_real_connections() {
    let fixture = SqliteProjectionFixture::new();
    let writer = fixture.connect().await;
    let id = ProjectionId::from_static("the_fixture_backs_the_suite_with_a_real_file");

    commit_one(&writer, &id, SequencePosition::FIRST).await;

    assert!(
        fixture.path().exists(),
        "the fixture must back the suite with a real temporary file on disk, and \
         nothing was written at {}. An in-memory stand-in passes most of the \
         suite and proves nothing about durable storage",
        fixture.path().display()
    );

    let observer = fixture.connect().await;
    assert_eq!(
        observer.probe_read(KEY).await.expect("the read succeeds"),
        Some(VALUE),
        "a second `connect` must be a second connection onto the same file, and \
         this one could not see what the first committed"
    );
    assert_eq!(
        observer.checkpoint(&id).await.expect("the read succeeds"),
        Checkpoint::Live {
            through: SequencePosition::FIRST
        },
        "a fresh handle must observe the checkpoint the first one committed"
    );
}

/// A stored position that is not a `SequencePosition` is reported, never
/// defaulted.
///
/// AC-004's second half, and EC-003. `SequencePosition` wraps a `NonZeroU64`, so
/// a stored `0` has no representation — and the two silent answers available
/// (`Live { through: 1 }`, or `NeverRun`) are both a lie about a row that exists.
#[tokio::test]
async fn a_corrupt_stored_position_is_reported_rather_than_defaulted() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_corrupt_stored_position");

    commit_one(&store, &id, SequencePosition::FIRST).await;

    fixture
        .raw_connection()
        .execute(
            "UPDATE projection_checkpoint SET position = 0 WHERE projection_id = ?",
            [id.as_str()],
        )
        .expect("the corruption is the test environment's, not the adapter's");

    match store.checkpoint(&id).await {
        Err(SqliteProjectionStoreError::InvalidPosition(0)) => {}
        outcome => panic!(
            "a stored position of `0` must surface as `InvalidPosition`, and this \
             store answered {outcome:?}. `Live {{ through: 1 }}` and `NeverRun` \
             are both silent lies about a row that is there"
        ),
    }
}

/// A stored authority this build does not know is reported, never inferred.
///
/// AC-004's first half from the other side: the authority is **read back from a
/// column**, so a value that is not one of the two discriminants is a corrupt
/// row rather than an invitation to assume `Live`.
#[tokio::test]
async fn a_corrupt_stored_authority_is_reported_rather_than_assumed_live() {
    let fixture = SqliteProjectionFixture::new();
    let store = fixture.connect().await;
    let id = ProjectionId::from_static("a_corrupt_stored_authority");

    commit_one(&store, &id, SequencePosition::FIRST).await;

    fixture
        .raw_connection()
        .execute(
            "UPDATE projection_checkpoint SET authority = 'sideways' WHERE projection_id = ?",
            [id.as_str()],
        )
        .expect("the corruption is the test environment's, not the adapter's");

    match store.checkpoint(&id).await {
        Err(SqliteProjectionStoreError::InvalidAuthority(found)) => {
            assert_eq!(
                found, "sideways",
                "the error must carry what was actually stored, so an operator \
                 can find the row rather than guess at it"
            );
        }
        outcome => panic!(
            "a stored authority this build does not know must surface as \
             `InvalidAuthority`, and this store answered {outcome:?}. Assuming \
             `Live` tells a reader that a half-built read model is authoritative"
        ),
    }
}

/// A **clone** of a store accepts the batch its origin began.
///
/// AC-006's second half. The stamp is minted per store *instance* and copied by
/// `Clone`, because a clone is the same store: it shares the `Arc`, the
/// connection and the file. A stamp derived from a pointer address, or minted in
/// `Clone`, makes a cloned store reject its own batches — and half the suite then
/// fails in ways that look like anything but this.
#[tokio::test]
async fn a_cloned_store_accepts_the_batch_its_origin_began() {
    let fixture = SqliteProjectionFixture::new();
    let origin = fixture.connect().await;
    let clone = origin.clone();
    let id = ProjectionId::from_static("a_cloned_store_accepts_its_origins_batch");

    let mut batch = origin.begin().await.unwrap();
    origin.probe_write(&mut batch, KEY, VALUE).await.unwrap();

    clone
        .commit(batch, &id, SequencePosition::FIRST, Authority::Live)
        .await
        .expect(
            "a clone is the same store — same `Arc`, same connection, same file — \
             so it must accept a batch its origin began",
        );

    assert_eq!(
        fixture
            .connect()
            .await
            .probe_read(KEY)
            .await
            .expect("the read succeeds"),
        Some(VALUE),
        "the clone's commit must be durable, or the acceptance above meant nothing"
    );
}

/// A batch begun on one **handle** is refused by another handle onto the same
/// file, by `commit`, by `reset` and by `rollback`.
///
/// AC-006's first half, and the semantics this adapter chooses where the port
/// leaves room: a second `connect` is a second `SqliteProjectionStore`, so it is
/// a different store instance and its stamp differs. Nothing is issued to SQLite
/// before the comparison, which is why the second half of this test can assert
/// that neither store moved.
#[tokio::test]
async fn a_batch_from_another_handle_is_refused_by_every_method_that_takes_one() {
    let fixture = SqliteProjectionFixture::new();
    let origin = fixture.connect().await;
    let stranger = fixture.connect().await;
    let id = ProjectionId::from_static("a_batch_from_another_handle");

    let mut batch = origin.begin().await.unwrap();
    origin.probe_write(&mut batch, KEY, VALUE).await.unwrap();
    match stranger
        .commit(batch, &id, SequencePosition::FIRST, Authority::Live)
        .await
    {
        Err(CommitError::ForeignBatch) => {}
        outcome => panic!("`commit` must answer `ForeignBatch`, and answered {outcome:?}"),
    }

    let mut batch = origin.begin().await.unwrap();
    origin.probe_delete_all(&mut batch).await.unwrap();
    match stranger.reset(batch, &id).await {
        Err(ResetError::ForeignBatch) => {}
        outcome => panic!("`reset` must answer `ForeignBatch`, and answered {outcome:?}"),
    }

    match stranger.rollback(origin.begin().await.unwrap()).await {
        Err(SqliteProjectionStoreError::ForeignBatch) => {}
        outcome => panic!("`rollback` must answer `ForeignBatch`, and answered {outcome:?}"),
    }

    assert_eq!(
        stranger.checkpoint(&id).await.expect("the read succeeds"),
        Checkpoint::NeverRun,
        "a refusal decided before any SQL is issued cannot have moved the \
         checkpoint"
    );
    assert_eq!(
        stranger.probe_read(KEY).await.expect("the read succeeds"),
        None,
        "a refusal decided before any SQL is issued cannot have written a row"
    );
}

/// Two concurrent opens of one path both succeed, and the schema is applied once.
///
/// AC-008's second half, and EC-004. `migrate` runs on **every** `open`, and the
/// fixture opens the same file several times per rule, so two `CREATE TABLE`s can
/// race. `IF NOT EXISTS` inside one `BEGIN IMMEDIATE` is what makes the loser a
/// no-op instead of an error.
///
/// Bare OS threads rather than tasks, and deliberately: an `open` outside any
/// tokio runtime is the configuration `Handle::try_current()` fails in, so this
/// also pins that construction is not where the runtime seam is needed.
#[test]
fn concurrent_opens_of_one_path_all_succeed() {
    /// Enough to make the race real without making the test a load generator.
    const OPENERS: usize = 8;

    let fixture = SqliteProjectionFixture::new();
    let barrier = std::sync::Barrier::new(OPENERS);

    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..OPENERS)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    SqliteProjectionStore::open(fixture.path()).map(|_| ())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("the opener thread did not panic"))
            .collect()
    });

    for outcome in &outcomes {
        assert!(
            outcome.is_ok(),
            "every concurrent `open` of one path must succeed — migration is \
             idempotent and safe under a concurrent open — and one answered \
             {outcome:?}"
        );
    }

    let connection = fixture.raw_connection();
    let checkpoint_tables: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'projection_checkpoint'",
            [],
            |row| row.get(0),
        )
        .expect("the read succeeds");
    assert_eq!(
        checkpoint_tables, 1,
        "the checkpoint table must exist exactly once after {OPENERS} concurrent \
         opens"
    );

    let event_tables: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'event'",
            [],
            |row| row.get(0),
        )
        .expect("the read succeeds");
    assert_eq!(
        event_tables, 0,
        "the projection store migrates on its **own** connection and its own \
         schedule: opening one must not apply the event store's migration"
    );
}

/// A file written by a build that knows a later migration is refused.
///
/// AC-008's version-marker half. The marker exists so that migration 2 has
/// something to test against — a schema with no version marker cannot be migrated
/// later without guessing — and a marker nothing reads is decoration, so this is
/// the read.
#[tokio::test]
async fn a_newer_projection_schema_is_refused() {
    let fixture = SqliteProjectionFixture::new();
    drop(fixture.connect().await);

    fixture
        .raw_connection()
        .execute(
            "UPDATE projection_meta SET v = ? WHERE k = 'schema_version'",
            [SCHEMA_VERSION + 1],
        )
        .expect("the test environment writes the marker, not the adapter");

    match SqliteProjectionStore::open(fixture.path()) {
        Err(SqliteProjectionStoreError::UnsupportedSchemaVersion { found, supported }) => {
            assert_eq!(
                (found, supported),
                (SCHEMA_VERSION + 1, SCHEMA_VERSION),
                "the refusal must name both versions, so an operator learns which \
                 build to run rather than that something is wrong"
            );
        }
        outcome => panic!(
            "a file at a later projection schema version must be refused rather \
             than operated on blind, and `open` answered {}",
            match outcome {
                Ok(_) => "Ok".to_owned(),
                Err(err) => format!("{err:?}"),
            }
        ),
    }
}

/// SY-31's watermark rule (#143), over the same fixture the projection suite
/// runs on: a runner's watermark kept under its reserved `sync/` id, in one
/// commit with a read-model row, and read back through a fresh connection.
#[tokio::test]
async fn watermark_advances_transactionally_with_a_read_model()
-> Result<(), happenstance_sync_testkit::Violation> {
    happenstance_sync_testkit::watermark_rules::watermark_advances_transactionally_with_a_read_model(
        async || SqliteProjectionFixture::new(),
    )
    .await?
    .report("watermark_advances_transactionally_with_a_read_model");
    Ok(())
}
