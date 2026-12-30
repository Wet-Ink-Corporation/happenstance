//! Migration 1, read back out of SQLite rather than asserted from the code
//! that wrote it.
//!
//! This target asks three questions the conformance suite never asks: *what did
//! SQLite actually create*, *do two concurrent opens agree*, and *is a pragma in
//! effect* — the last one because SQLite silently accepts a pragma it does not
//! recognise, so a statement that executed is not a setting that took.
//!
//! Everything here runs real SQL against a real temporary file through a real
//! [`rusqlite::Connection`]. Nothing is doubled: there is no fake driver, no
//! in-memory stand-in for the file, and no second hand-rolled encoding.
//!
//! Each half is gated on the feature that provides it, so nothing here compiles
//! a test against a module that was configured out. The event-store half is the
//! file-level `#![cfg]` below; the projection half is one `#[test]`, gated at its
//! own boundary, because `projection-store` is off by default and widening the
//! file-level attribute would take the pragma readbacks out of the default build
//! with it.
//!
//! That second gate is newer than this sentence's first draft, which claimed the
//! property for the whole file while one assertion mid-body of
//! `pragmas_are_in_effect_on_every_connection` reached
//! `happenstance_sqlite::projection_store` unguarded — so `cargo test -p
//! happenstance-sqlite` did not compile at all. No gate step caught it: the
//! `cargo hack` feature powerset runs `--no-dev-deps`, which cannot be combined
//! with `--all-targets` and so never builds a test target, and every other step
//! passes `--all-features`.
//!
//! # Why the gate was not widened to catch the next one, and what was measured
//!
//! The obvious repair is a second `cargo hack` step carrying `--all-targets`
//! (the existing one cannot: `cargo hack` 0.6.45 answers *"--no-dev-deps may not
//! be used together with --all-targets"*, because `--no-dev-deps` rewrites each
//! manifest). It was measured before being declined. `cargo hack check
//! --workspace --feature-powerset --all-targets --keep-going`, 2026-09-03 at
//! rustc 1.97.1: **68 of 214 configurations fail.** Four are this bug, fixed
//! here. The other 64 are `happenstance`, every one an `error[E0432]` on
//! `happenstance::Json` and `happenstance::commit` from four test targets that
//! assume the `json` and `memory` features their crate's `default` supplies —
//! the same defect in a crate this change does not own.
//!
//! So the step stays out rather than arriving red, and this paragraph is what a
//! step would have been: a gate step that cannot go green is not a gate step,
//! and one softened with a skip list is worse than none. Adding it is right
//! once `happenstance`'s 64 are fixed, and it will owe `--locked` — it rewrites
//! no manifest, so the exemption the existing powerset step relies on does not
//! reach it.

#![cfg(feature = "event-store")]
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use happenstance_core::{AppendError, Event, SendEventStore, StoreId};
use happenstance_sqlite::connection::{
    BUSY_TIMEOUT_MS, ConnectionSettings, JOURNAL_MODE, SYNCHRONOUS, open_configured,
};
use happenstance_sqlite::event_store::{SCHEMA_VERSION, SqliteEventStore, SqliteEventStoreError};
use rusqlite::Connection;

/// A temporary database path that deletes itself, and its WAL sidecars, on drop.
///
/// A process-local ordinal plus the process id, in the shape
/// `crates/happenstance-testkit/tests/fixture_instruments.rs:95-102` already
/// uses: no new dependency, and two tests in this file can never collide on a
/// path — which is what would otherwise make the concurrent-open criterion flaky
/// in exactly the way that gets a test deleted.
#[derive(Debug)]
struct TempDb(PathBuf);

impl TempDb {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "happenstance-sqlite-{label}-{}-{ordinal}.db",
            std::process::id()
        ));
        // A leftover from a previous run would make "a path that has never been
        // migrated" a lie.
        let _ = std::fs::remove_file(&path);
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(path));
        }
    }
}

/// A raw connection onto the file, opened by the test rather than by the store.
///
/// Every assertion about *what is in the file* is made through one of these, so
/// that a wrong `open` cannot both write the file and describe it.
fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

/// The smallest valid event, for the identity assertions below.
fn event(event_type: &str) -> Event {
    Event::new(event_type, &b"{}"[..]).unwrap()
}

/// How many rows the `event` table holds, read through a raw connection.
fn rows(path: &Path) -> i64 {
    raw(path)
        .query_row("SELECT count(*) FROM event", [], |row| row.get(0))
        .unwrap()
}

/// The names SQLite reports for the objects this crate created, with its own
/// internal ones (`sqlite_sequence`, the `UNIQUE` auto-index) filtered out.
fn schema_objects(connection: &Connection) -> BTreeSet<(String, String)> {
    let mut statement = connection
        .prepare("SELECT type, name FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap();

    rows.map(Result::unwrap)
        .filter(|(_, name)| !name.starts_with("sqlite_"))
        .collect()
}

/// The `CREATE …` text SQLite stored for one object.
fn create_sql(connection: &Connection, name: &str) -> String {
    connection
        .query_row(
            "SELECT sql FROM sqlite_master WHERE name = ?",
            [name],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
}

/// `(name, primary-key ordinal)` for every column of `table`, in declared order.
///
/// The primary-key ordinal is the load-bearing half: it is what tells a covering
/// column apart from a key column, and writing
/// `PRIMARY KEY (tag, position, event_type)` compiles, passes every conformance
/// rule, and destroys the position-sorted range the amendment exists for.
fn columns(connection: &Connection, table: &str) -> Vec<(String, i64)> {
    let mut statement = connection
        .prepare("SELECT name, pk FROM pragma_table_info(?) ORDER BY cid")
        .unwrap();
    let rows = statement
        .query_map([table], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// Every `EXPLAIN QUERY PLAN` detail line for `sql`.
fn query_plan(connection: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> Vec<String> {
    let mut statement = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let rows = statement
        .query_map(params, |row| row.get::<_, String>(3))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// AC-001 — migration 1 creates the schema ADR-0022 amended, and the amendment
/// is visible in the *plan* rather than only in the DDL text.
///
/// The public open path now goes on to migration 3, which adds two objects.
/// The five-object set at version 2 is asserted by
/// `src/event_store/write_group/tests/version_2.rs::version_2_creates_the_amended_schema`.
#[test]
fn migration_creates_the_amended_schema() {
    let db = TempDb::new("amended-schema");
    let store = SqliteEventStore::open(db.path()).unwrap();
    drop(store);

    let connection = raw(db.path());

    let objects = schema_objects(&connection);
    let expected: BTreeSet<(String, String)> = [
        ("index", "event_type_idx"),
        ("table", "event"),
        ("table", "event_removed"),
        ("table", "event_tag"),
        ("table", "store_meta"),
        ("table", "tag_cardinality"),
        ("trigger", "event_record_removal"),
    ]
    .into_iter()
    .map(|(kind, name)| (kind.to_owned(), name.to_owned()))
    .collect();
    assert_eq!(objects, expected, "sqlite_master after migration 3");

    assert_event_table(&connection);
    assert_origin_pair_is_one_unique(&connection);
    assert_event_tag_key_and_covering_column(&connection);

    // The schema-version marker, so migration 2 has something to test against.
    let version: i64 = connection
        .query_row(
            "SELECT CAST(v AS INTEGER) FROM store_meta WHERE k = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, i64::from(SCHEMA_VERSION));

    assert_a_tag_and_type_probe_never_touches_event(&connection);
}

/// `event` carries an `AUTOINCREMENT` position and every column the log needs.
fn assert_event_table(connection: &Connection) {
    let event_sql = create_sql(connection, "event");
    assert!(
        event_sql.contains("AUTOINCREMENT"),
        "position must be AUTOINCREMENT so a position is never reused after a \
         delete; got: {event_sql}"
    );
    let event_columns: Vec<String> = columns(connection, "event")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for column in [
        "position",
        "event_type",
        "data",
        "metadata",
        "tags",
        "origin_store",
        "origin_position",
        "recorded_at",
    ] {
        assert!(
            event_columns.iter().any(|name| name == column),
            "event is missing the {column} column; got {event_columns:?}"
        );
    }
}

/// The `EventId` origin pair is one `UNIQUE` constraint over both columns, in
/// order — not two separate ones, and not none.
fn assert_origin_pair_is_one_unique(connection: &Connection) {
    let unique_indexes: Vec<String> = {
        let mut statement = connection
            .prepare("SELECT name FROM pragma_index_list('event') WHERE \"unique\" = 1")
            .unwrap();
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(
        unique_indexes.len(),
        1,
        "exactly one UNIQUE constraint is expected on event, over the origin \
         pair together; got {unique_indexes:?}"
    );
    let origin_columns: Vec<String> = {
        let mut statement = connection
            .prepare("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
            .unwrap();
        let rows = statement
            .query_map([&unique_indexes[0]], |row| row.get::<_, String>(0))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    assert_eq!(
        origin_columns,
        vec!["origin_store".to_owned(), "origin_position".to_owned()],
        "the EventId origin pair must be UNIQUE together, not separately"
    );
}

/// `event_tag` is `WITHOUT ROWID`, keyed `(tag, position)` in that order, with
/// `event_type` carried as a **non-key** covering column.
fn assert_event_tag_key_and_covering_column(connection: &Connection) {
    let tag_sql = create_sql(connection, "event_tag");
    assert!(
        tag_sql.to_uppercase().contains("WITHOUT ROWID"),
        "event_tag must be WITHOUT ROWID; got: {tag_sql}"
    );
    let tag_columns = columns(connection, "event_tag");
    let key: Vec<(String, i64)> = tag_columns
        .iter()
        .filter(|(_, pk)| *pk > 0)
        .cloned()
        .collect();
    assert_eq!(
        key,
        vec![("tag".to_owned(), 1), ("position".to_owned(), 2)],
        "the key stays (tag, position), in that order"
    );
    assert_eq!(
        tag_columns
            .iter()
            .find(|(name, _)| name == "event_type")
            .map(|(_, pk)| *pk),
        Some(0),
        "event_type is a covering column and NOT part of the key: in the key it \
         breaks the position ordering the amendment exists to preserve"
    );
}

/// NF-001, asserted rather than assumed: a tag-plus-type probe is answerable
/// from `event_tag` alone.
///
/// The assertion is on the *absence* of the `event` table in the plan rather
/// than a pattern match on SQLite's phrasing, which changes between versions and
/// would make this brittle for no gain.
fn assert_a_tag_and_type_probe_never_touches_event(connection: &Connection) {
    let plan = query_plan(
        connection,
        "SELECT position FROM event_tag WHERE tag = ? AND event_type IN (?)",
        &[&"course:c1", &"student.enrolled"],
    );
    assert!(!plan.is_empty(), "EXPLAIN QUERY PLAN returned no rows");
    for detail in &plan {
        let touches_event = detail
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| word == "event");
        assert!(
            !touches_event,
            "a tag-plus-type probe must not join back to `event` — that walk \
             happens under the BEGIN IMMEDIATE write lock and serialises every \
             writer. Plan: {plan:?}"
        );
    }
}

/// AC-002 — `migrate` runs on every connect, so a second open must change
/// nothing a caller could observe.
#[test]
fn second_open_of_a_migrated_file_changes_nothing() {
    let db = TempDb::new("second-open");

    let first = SqliteEventStore::open(db.path()).unwrap();
    let before = schema_objects(&raw(db.path()));
    let first_id = first.store_id();

    let second = SqliteEventStore::open(db.path()).unwrap();
    let after = schema_objects(&raw(db.path()));

    assert_eq!(
        before, after,
        "a second open added or dropped a schema object"
    );
    assert_eq!(
        first_id,
        second.store_id(),
        "a second open minted a second incarnation"
    );

    let identity_rows: i64 = raw(db.path())
        .query_row(
            "SELECT count(*) FROM store_meta WHERE k = 'store_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(identity_rows, 1);
}

/// AC-003 — N concurrent opens of a *fresh* path agree on one incarnation.
///
/// The threads rendezvous on a barrier before calling `open`, because N threads
/// that never actually overlap prove nothing. The assertion is a *set* property
/// — one distinct `StoreId` — which holds at any N above one and does not pin a
/// literal that would collide with the live 8-versus-64 contender question.
///
/// The object count is version 3's, seven. Version 2's five, under the same
/// eight-way race, is asserted by
/// `src/event_store/write_group/tests/version_2.rs::concurrent_version_2_migrations_agree_on_one_store_id`.
#[test]
fn concurrent_opens_of_a_fresh_file_agree_on_one_store_id() {
    let db = TempDb::new("concurrent-open");
    let contenders = 8;
    let barrier = Arc::new(Barrier::new(contenders));

    let ids: BTreeSet<StoreId> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..contenders)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let path = db.path().to_path_buf();
                scope.spawn(move || {
                    barrier.wait();
                    SqliteEventStore::open(&path).unwrap().store_id()
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });

    assert_eq!(
        ids.len(),
        1,
        "the loser of the INSERT OR IGNORE race must adopt the winner's value \
         by reading it back, not keep the one it generated; observed {ids:?}"
    );

    let connection = raw(db.path());
    let identity_rows: i64 = connection
        .query_row(
            "SELECT count(*) FROM store_meta WHERE k = 'store_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(identity_rows, 1);
    assert_eq!(schema_objects(&connection).len(), 7);
}

/// AC-004 — the incarnation is persisted, not re-minted, and is stored in a form
/// a 128-bit value survives.
#[test]
fn store_id_survives_a_close_and_reopen() {
    let db = TempDb::new("identity-reopen");

    let minted = {
        let store = SqliteEventStore::open(db.path()).unwrap();
        store.store_id()
    };

    let reopened = SqliteEventStore::open(db.path()).unwrap();
    assert_eq!(minted, reopened.store_id());
    assert_eq!(
        StoreId::from_bytes(reopened.store_id().to_bytes()),
        minted,
        "to_bytes must round-trip the persisted value"
    );

    // Bytes or text, never an integer and never a pair of integers: Workers SQL
    // widens an integer through a JS number and bounds it at 2^53.
    let (kind, length): (String, i64) = raw(db.path())
        .query_row(
            "SELECT typeof(v), length(v) FROM store_meta WHERE k = 'store_id'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(
        kind == "blob" || kind == "text",
        "a StoreId is persisted as bytes or text, never as an integer; got {kind}"
    );
    if kind == "blob" {
        assert_eq!(length, 16);
    }
}

/// AC-005 — mint-once is legitimised by an explicit re-mint, which is what VT-6
/// charges for the permission.
#[test]
fn remint_replaces_the_persisted_identity() {
    let db = TempDb::new("remint");

    let before = SqliteEventStore::open(db.path()).unwrap().store_id();
    let minted = SqliteEventStore::remint_identity(db.path()).unwrap();
    let after = SqliteEventStore::open(db.path()).unwrap().store_id();

    assert_ne!(before, minted, "a re-mint must produce a fresh value");
    assert_eq!(minted, after, "the re-opened handle reports the new value");

    let identity_rows: i64 = raw(db.path())
        .query_row(
            "SELECT count(*) FROM store_meta WHERE k = 'store_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(identity_rows, 1, "a re-mint replaces, it does not append");
}

/// R-3 — an append through a handle the file has outgrown is refused, not
/// stamped under the incarnation that was retired.
///
/// VT-6 permits mint-once **only if** an adapter can detect that its state was
/// restored or cloned, **or** the deployment is documented to invoke the
/// re-mint. This adapter takes the second branch, so `remint_identity`'s
/// documented procedure is the half of the permission it rests on — and that
/// procedure says *"Run it with nothing else holding the database open"*, a
/// precondition nothing enforced. A live handle keeps the `store_id` it read at
/// construction, so after a re-mint it goes on minting `EventId`s under the
/// retired incarnation; the collision surfaces only when a replication peer sees
/// the same `(StoreId, SequencePosition)` twice, and by then its dedup has
/// dropped real facts.
///
/// The cross-process and restore-from-backup cases are genuinely undetectable
/// from inside SQLite, and VT-6's `Rejects:` paragraph accepts that risk in
/// terms. This is the strictly narrower **in-process** one: no external actor is
/// involved, and the split is visible to the program that caused it — under a
/// lock the writer is already holding.
#[tokio::test]
async fn an_append_through_a_handle_the_file_has_outgrown_is_refused() {
    let db = TempDb::new("outgrown-handle");
    let store = SqliteEventStore::open(db.path()).unwrap();
    let retired = store.store_id();

    store.append(&[event("Before")], None).await.unwrap();
    let before = rows(db.path());

    let minted = SqliteEventStore::remint_identity(db.path()).unwrap();
    assert_ne!(
        retired, minted,
        "the re-mint must move the persisted identity"
    );

    let refused = store
        .append(&[event("After")], None)
        .await
        .expect_err("the stale handle must not stamp an event under the retired incarnation");
    assert!(
        matches!(
            refused,
            AppendError::Store(SqliteEventStoreError::IdentityMoved { handle, persisted })
                if handle == retired && persisted == minted
        ),
        "the refusal must name both incarnations, so an operator can tell which \
         handle to drop; got {refused:?}"
    );
    assert_eq!(
        rows(db.path()),
        before,
        "a refused append leaves the file as it was"
    );

    // The file is not poisoned: a handle opened after the re-mint appends under
    // the new incarnation, which is the whole point of the procedure.
    let fresh = SqliteEventStore::open(db.path()).unwrap();
    assert_eq!(fresh.store_id(), minted);
    fresh.append(&[event("After")], None).await.unwrap();
    assert_eq!(rows(db.path()), before + 1);
}

/// AC-006 — `recorded_at` is returned as stored, and neither `open` nor
/// `migrate` writes to it.
///
/// The row is inserted by the test through real SQL on a real file, which is
/// legitimate precisely because it is not a double: appending is a slice-mate's,
/// and what is testable here is the half the reopen rules depend on.
#[test]
fn recorded_at_is_returned_as_stored_after_a_reopen() {
    let db = TempDb::new("recorded-at");
    let stamped = 1_234_567_890_123_i64;

    let store = SqliteEventStore::open(db.path()).unwrap();
    let store_id = store.store_id();
    {
        let connection = raw(db.path());
        connection
            .execute(
                "INSERT INTO event \
                 (event_type, data, metadata, tags, origin_store, origin_position, recorded_at) \
                 VALUES ('test.stamped', X'7B7D', NULL, X'1F', ?, 1, ?)",
                rusqlite::params![&store_id.to_bytes()[..], stamped],
            )
            .unwrap();
    }
    drop(store);

    let reopened = SqliteEventStore::open(db.path()).unwrap();
    let read_back: i64 = raw(db.path())
        .query_row(
            "SELECT recorded_at FROM event WHERE event_type = 'test.stamped'",
            [],
            |row| row.get(0),
        )
        .unwrap();

    assert_eq!(
        read_back, stamped,
        "a store whose reopen re-stamps hands every auditor the time of the \
         last restart"
    );
    // A third open, to be sure the value is not drifting one open at a time.
    drop(reopened);
    let _ = SqliteEventStore::open(db.path()).unwrap();
    let read_again: i64 = raw(db.path())
        .query_row(
            "SELECT recorded_at FROM event WHERE event_type = 'test.stamped'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(read_again, stamped);
}

/// AC-007 — the three pragmas are read back off the live connection, per handle.
///
/// A pragma that was executed is not a pragma that is in effect: SQLite silently
/// accepts one it does not recognise.
///
/// The projection store's half of AC-007 is
/// `projection_store_open_configures_its_connection` — not a link, because that
/// item does not exist in this crate's default configuration — split out so that
/// this one keeps running when `projection-store` is off.
#[test]
fn pragmas_are_in_effect_on_every_connection() {
    let db = TempDb::new("pragmas");

    let first = SqliteEventStore::open(db.path()).unwrap();
    let second = SqliteEventStore::open(db.path()).unwrap();

    for (label, settings) in [
        ("first handle", first.settings().unwrap()),
        ("second handle", second.settings().unwrap()),
    ] {
        assert_eq!(
            settings.journal_mode(),
            JOURNAL_MODE,
            "{label}: WAL is what makes two connections onto one file workable"
        );
        assert_eq!(
            settings.synchronous(),
            SYNCHRONOUS,
            "{label}: synchronous is ADR-0022's stated value"
        );
        assert_ne!(
            settings.synchronous(),
            0,
            "{label}: PRAGMA synchronous = OFF is named by CF-14 as the wrong \
             implementation the reopen rule exists to reject"
        );
        assert!(
            settings.busy_timeout_ms() > 0,
            "{label}: a zero busy timeout turns ordinary contention into a \
             conformance failure that is not about this adapter's logic"
        );
        assert_eq!(
            settings.busy_timeout_ms(),
            i64::try_from(BUSY_TIMEOUT_MS).unwrap(),
            "{label}: the timeout is finite — an unbounded handler converts a \
             livelock into a hung CI job that names no rule"
        );
    }

    // Both stores' connections are configured through the same one function, so
    // any handle it hands back runs under the same three values read off the
    // same kind of live connection. `open_configured` is compiled in under
    // `event-store` as well as under `projection-store`, so this stays here,
    // where it runs under the crate's default features.
    let shared_connection = open_configured(db.path()).unwrap();
    let settings = ConnectionSettings::read_back(&shared_connection).unwrap();
    assert_eq!(settings.journal_mode(), JOURNAL_MODE);
    assert_eq!(settings.synchronous(), SYNCHRONOUS);
    assert_eq!(
        settings.busy_timeout_ms(),
        i64::try_from(BUSY_TIMEOUT_MS).unwrap(),
        "a projection connection with no busy timeout fails immediately against \
         the event store's BEGIN IMMEDIATE write lock"
    );
}

/// #572 — a build that can replicate syncs every commit, and one that cannot
/// keeps ADR-0022's `NORMAL`.
///
/// The levels are written out rather than compared with `SYNCHRONOUS`, which
/// would agree with itself at any value. The wrong implementation this rejects
/// is the one that shipped to `0.8.0`: `NORMAL` under `sync`, where a power cut
/// takes back an event a peer already holds and the next append reuses its
/// identity. `experiments/synced-tail-power-cut` is that loss, end to end.
///
/// `fullfsync` is asserted on every platform because SQLite keeps the flag on
/// every platform, and acts on it only on Apple's.
#[test]
fn a_replicating_build_syncs_every_commit() {
    const NORMAL: i64 = 1;
    const FULL: i64 = 2;
    let (level, fullfsync) = if cfg!(feature = "sync") {
        (FULL, 1)
    } else {
        (NORMAL, 0)
    };
    let db = TempDb::new("synced-commit");

    let store = SqliteEventStore::open(db.path()).unwrap();
    assert_eq!(store.settings().unwrap().synchronous(), level);

    let connection = open_configured(db.path()).unwrap();
    let flag: i64 = connection
        .query_row("PRAGMA fullfsync", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        flag, fullfsync,
        "fsync alone does not empty an Apple drive's cache"
    );
}

/// AC-007, the projection store's half — that `open_configured` is genuinely the
/// path `SqliteProjectionStore::open` takes, observed rather than asserted from
/// the source.
///
/// On a file nothing else has ever touched, the journal mode left behind is the
/// one that `open` set before its own migration ran. WAL is a persistent
/// property of the file, which is what makes the observation outlive the
/// connection.
///
/// This assertion used to be a `catch_unwind` around a `todo!()`, with a message
/// telling whoever landed the projection migration to assert on the return value
/// instead. `projection-store-passes-the-borrowed-suite` landed it, so this is
/// that assertion.
///
/// # Why the `cfg` is here and not on the file
///
/// This is the only assertion in this target that names
/// `happenstance_sqlite::projection_store`, and that module is behind
/// `projection-store` — which left `default` under PS-3's verdict and ADR-0036
/// and is not coming back. Widening the file-level `#![cfg(feature =
/// "event-store")]` to cover both would take the pragma readbacks out of the
/// default build with it, which is the coverage this file exists for; leaving
/// the reference buried mid-body of a `cfg`-less test made `cargo test -p
/// happenstance-sqlite` an `error[E0433]` rather than a smaller run. The gate
/// is therefore written at the test boundary, where a reader can see which
/// feature buys which test.
#[cfg(feature = "projection-store")]
#[test]
fn projection_store_open_configures_its_connection() {
    let untouched = TempDb::new("projection-open");
    happenstance_sqlite::projection_store::SqliteProjectionStore::open(untouched.path())
        .expect("the projection store's migration has landed, and must apply cleanly");
    let mode: String = raw(untouched.path())
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        mode.to_lowercase(),
        JOURNAL_MODE,
        "SqliteProjectionStore::open must configure its connection before it \
         migrates"
    );
}

/// AC-008 — the published `# Intended schema` block is the schema.
///
/// Compared mechanically rather than by review: a reviewer reading SQL prose
/// against SQL code is exactly the check that passes by fatigue.
#[test]
fn module_doc_schema_matches_sqlite_master() {
    const SOURCE: &str = include_str!("../src/event_store.rs");

    let db = TempDb::new("module-doc");
    let _store = SqliteEventStore::open(db.path()).unwrap();

    let documented = documented_objects(SOURCE);
    assert!(
        !documented.is_empty(),
        "the `# Intended schema` block was not found in src/event_store.rs"
    );
    assert_eq!(
        documented,
        schema_objects(&raw(db.path())),
        "the published schema block and the database `migrate` creates disagree"
    );

    assert!(
        !SOURCE.contains("are absent from the schema"),
        "the contains_event_id comment still says the origin columns are absent \
         from the schema; migration 1 creates them"
    );
}

/// The `(type, name)` of every object the module doc's SQL block declares.
fn documented_objects(source: &str) -> BTreeSet<(String, String)> {
    let block: String = source
        .lines()
        .skip_while(|line| !line.contains("# Intended schema"))
        .skip_while(|line| !line.contains("```sql"))
        .skip(1)
        .take_while(|line| !line.contains("```"))
        .map(|line| line.trim_start().trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join(" ");

    let mut out = BTreeSet::new();
    let upper = block.to_uppercase();
    for (keyword, kind) in [
        ("CREATE TABLE ", "table"),
        ("CREATE INDEX ", "index"),
        ("CREATE TRIGGER ", "trigger"),
    ] {
        let mut cursor = 0;
        while let Some(offset) = upper[cursor..].find(keyword) {
            let start = cursor + offset + keyword.len();
            let name = block[start..]
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .find(|word| !word.is_empty() && !word.eq_ignore_ascii_case("IF"))
                .unwrap_or_default();
            if !name.is_empty() && !name.eq_ignore_ascii_case("NOT") {
                out.insert((kind.to_owned(), name.to_owned()));
            }
            cursor = start;
        }
    }
    out
}

/// The settings type is reachable and reports what it read, which is what makes
/// every assertion above about a *live* connection rather than a constant.
#[test]
fn settings_report_what_the_connection_answered() {
    let db = TempDb::new("settings-shape");
    let connection = open_configured(db.path()).unwrap();
    let settings = ConnectionSettings::read_back(&connection).unwrap();

    assert_eq!(settings.journal_mode(), JOURNAL_MODE);
    assert_eq!(settings.synchronous(), SYNCHRONOUS);
    assert!(settings.busy_timeout_ms() > 0);
}

/// A file as a version-1 build left it: migration 1's tables, the marker at 1,
/// an identity, and one row written before write groups existed.
///
/// Written out here, rather than produced by the crate, because no build of the
/// crate under test writes a version-1 file any more; the text is migration 1
/// as published at `0.2.0`, which is frozen.
fn version_1_file(path: &Path) {
    raw(path)
        .execute_batch(
            "CREATE TABLE event (
                position        INTEGER PRIMARY KEY AUTOINCREMENT,
                event_type      TEXT    NOT NULL,
                data            BLOB    NOT NULL,
                metadata        BLOB,
                tags            BLOB    NOT NULL,
                origin_store    BLOB,
                origin_position INTEGER,
                recorded_at     INTEGER NOT NULL,
                UNIQUE (origin_store, origin_position)
            );
            CREATE INDEX event_type_idx ON event(event_type, position);
            CREATE TABLE event_tag (
                tag        TEXT    NOT NULL,
                position   INTEGER NOT NULL REFERENCES event(position),
                event_type TEXT    NOT NULL,
                PRIMARY KEY (tag, position)
            ) WITHOUT ROWID;
            CREATE TABLE tag_cardinality (
                tag    TEXT    PRIMARY KEY,
                events INTEGER NOT NULL
            ) WITHOUT ROWID;
            CREATE TABLE store_meta (
                k TEXT PRIMARY KEY,
                v BLOB NOT NULL
            ) WITHOUT ROWID;
            INSERT INTO store_meta (k, v) VALUES ('schema_version', 1);
            INSERT INTO store_meta (k, v) VALUES ('store_id', X'0123456789ABCDEF0123456789ABCDEF');
            INSERT INTO event (event_type, data, metadata, tags, origin_store, origin_position, recorded_at)
                VALUES ('Legacy', X'7B7D', NULL, X'1F', X'0123456789ABCDEF0123456789ABCDEF', 1, 0);",
        )
        .unwrap();
}

/// The marker the file carries, read through a raw connection.
fn marker(path: &Path) -> i64 {
    raw(path)
        .query_row(
            "SELECT CAST(v AS INTEGER) FROM store_meta WHERE k = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

/// #420 — migration 2 adds the write-group columns to a version-1 file, raises
/// its marker to 2 in the same transaction, and leaves the rows it held alone.
///
/// A second open is the half that fails if the `ALTER` is not gated on the
/// marker: `ADD COLUMN` has no `IF NOT EXISTS`, so running it again refuses
/// with a duplicate column.
///
/// The public open goes on to migration 3, so the marker it leaves is 3. The
/// marker at 2 and `WRITE_GROUP_SCHEMA_VERSION == 2`, with the columns and the
/// legacy row, are asserted against a real version-2 file by
/// `src/event_store/write_group/tests/version_2.rs::migration_2_adds_write_groups_to_a_version_1_file`.
#[test]
fn migration_2_adds_write_groups_to_a_version_1_file() {
    let db = TempDb::new("migration-2");
    version_1_file(db.path());

    let store = SqliteEventStore::open(db.path()).unwrap();
    drop(store);
    let reopened = SqliteEventStore::open(db.path())
        .expect("a second open of the migrated file must not run the ALTER again");

    assert_eq!(
        reopened.store_id().to_bytes()[0],
        0x01,
        "the identity survives"
    );
    let names: Vec<String> = columns(&raw(db.path()), "event")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert!(
        names.iter().any(|name| name == "write_group")
            && names.iter().any(|name| name == "group_guard"),
        "migration 2 did not add the write-group columns; got {names:?}"
    );
    assert_eq!(marker(db.path()), 3, "the marker was not raised to 3");
    assert_eq!(SCHEMA_VERSION, 3);
    let legacy: (i64, Option<i64>) = raw(db.path())
        .query_row(
            "SELECT count(*), max(write_group) FROM event WHERE event_type = 'Legacy'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        legacy,
        (1, None),
        "the legacy row must survive with no write group: nothing recorded which rows one call wrote"
    );
}

/// #420 — `new` never migrates, so on a version-1 file it refuses with a
/// typed error naming both versions, rather than wrapping the file and failing
/// the first append with `no such column: write_group`. The file is left as it
/// was, and `open_on`, the documented remedy, then migrates it.
///
/// The wrong implementation it rejects is the check `new` had: only
/// `version > SCHEMA_VERSION`, which accepts every older file.
///
/// `open_on` now migrates to 3. The marker at 2 after migrating the version-1
/// file is asserted by
/// `src/event_store/write_group/tests/version_2.rs::migrating_a_version_1_file_leaves_it_at_2`;
/// `new` accepting the migrated file stays here, at 3, because this build's
/// `new` accepts no version-2 file.
#[test]
fn new_refuses_a_version_1_file_until_it_is_migrated() {
    let db = TempDb::new("new-v1");
    version_1_file(db.path());

    let refused = SqliteEventStore::new(raw(db.path()))
        .expect_err("`new` must refuse a file migration 2 has not reached");
    assert!(
        matches!(
            refused,
            SqliteEventStoreError::SchemaNeedsMigration {
                found: 1,
                required: SCHEMA_VERSION,
                ..
            }
        ),
        "expected SchemaNeedsMigration {{ found: 1, required: {SCHEMA_VERSION} }}, got {refused:?}"
    );
    assert_eq!(marker(db.path()), 1, "`new` must not migrate the file");

    let migrated = SqliteEventStore::open_on(raw(db.path()))
        .expect("`open_on` migrates the file `new` refused");
    drop(migrated);
    assert_eq!(marker(db.path()), 3);
    SqliteEventStore::new(raw(db.path())).expect("`new` accepts the migrated file");
}

/// #420 — a fresh file takes the same path as an old one and lands at the
/// current version, 3, with the write-group column. Named
/// `a_fresh_file_is_created_at_version_2_with_write_groups` until migration 3;
/// that version-2 assertion is now
/// `src/event_store/write_group/tests/version_2.rs::a_fresh_file_is_created_at_version_2_with_write_groups`.
#[test]
fn a_fresh_file_is_created_at_version_3_with_write_groups() {
    let db = TempDb::new("fresh-v2");
    let store = SqliteEventStore::open(db.path()).unwrap();
    drop(store);

    assert_eq!(marker(db.path()), 3);
    let names: Vec<String> = columns(&raw(db.path()), "event")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert!(
        names.iter().any(|name| name == "write_group"),
        "got {names:?}"
    );
}

/// #420 — every row of one append carries the position of the append's first
/// row as its write group, and only that first row may carry a guard, which a
/// local append never has.
#[tokio::test]
async fn an_append_stamps_its_rows_with_one_write_group() {
    let db = TempDb::new("append-stamps");
    let store = SqliteEventStore::open(db.path()).unwrap();

    let last = store
        .append(&[event("One"), event("Two"), event("Three")], None)
        .await
        .unwrap();
    store.append(&[event("Four")], None).await.unwrap();

    let stamped: Vec<(i64, Option<i64>, Option<Vec<u8>>)> = {
        let connection = raw(db.path());
        let mut statement = connection
            .prepare("SELECT position, write_group, group_guard FROM event ORDER BY position")
            .unwrap();
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap();
        rows.map(Result::unwrap).collect()
    };
    let positions: Vec<i64> = stamped.iter().map(|(position, ..)| *position).collect();
    let [first, _, third, fourth] = positions[..] else {
        panic!("four rows were appended; the file holds {stamped:?}");
    };
    assert_eq!(i64::try_from(last.get()).unwrap(), third);
    let groups: Vec<Option<i64>> = stamped.iter().map(|(_, group, _)| *group).collect();
    assert_eq!(
        groups,
        [Some(first), Some(first), Some(first), Some(fourth)]
    );
    let guards: Vec<Option<&[u8]>> = stamped.iter().map(|(.., guard)| guard.as_deref()).collect();
    assert_eq!(
        guards,
        [None, None, None, None],
        "a local append stored a guard"
    );
}

/// The shape ES-38 names, measured on real SQLite: a rowid table without
/// `AUTOINCREMENT` hands a deleted tail's id out again, and restarts once it
/// is empty; the same table with `AUTOINCREMENT` does neither.
///
/// The evidence that `RowidReuseFixture` and `TruncatingWhenEmptyFixture` in
/// the testkit's mutation coverage model real SQLite rather than a guess, and
/// that `assert_event_table`'s `AUTOINCREMENT` check is what ES-38's rule
/// (`positions_are_not_reused_after_removal`) stands on for this adapter. At
/// the end of the file so that no cited line above it moves. Only ids
/// `last_insert_rowid()` returned are compared.
#[test]
fn a_rowid_table_without_autoincrement_hands_out_the_deleted_tails_position() {
    let connection = Connection::open_in_memory().expect("an in-memory database opens");
    connection
        .execute_batch(
            "CREATE TABLE bare (id INTEGER PRIMARY KEY, v TEXT);
             CREATE TABLE counted (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT);",
        )
        .expect("both tables are created");
    let insert = |table: &str| -> i64 {
        connection
            .execute(&format!("INSERT INTO {table} (v) VALUES ('x')"), [])
            .expect("an insert lands");
        connection.last_insert_rowid()
    };
    let delete = |table: &str, id: i64| {
        connection
            .execute(&format!("DELETE FROM {table} WHERE id >= ?1"), [id])
            .expect("a delete runs");
    };

    for table in ["bare", "counted"] {
        let first = insert(table);
        insert(table);
        let tail = insert(table);
        delete(table, tail);
        let next = insert(table);
        if table == "bare" {
            assert_eq!(
                next, tail,
                "without AUTOINCREMENT the deleted tail's id is reused"
            );
        } else {
            assert!(
                next > tail,
                "AUTOINCREMENT never reuses: {next} after {tail}"
            );
        }

        delete(table, first);
        let restarted = insert(table);
        if table == "bare" {
            assert_eq!(
                restarted, first,
                "an emptied rowid table restarts at its first id"
            );
        } else {
            assert!(
                restarted > next,
                "an emptied AUTOINCREMENT table does not restart: {restarted} after {next}"
            );
        }
    }
}

/// A file as a version-2 build left it: [`version_1_file`] with migration 2
/// applied by hand and the marker at 2, the legacy row still in it.
///
/// Written out for [`version_1_file`]'s reason: no build of the crate under
/// test leaves a file at 2 any more, and migration 2 as published at `0.7.0`
/// is frozen.
fn version_2_file(path: &Path) {
    version_1_file(path);
    raw(path)
        .execute_batch(
            "ALTER TABLE event ADD COLUMN write_group INTEGER;
             ALTER TABLE event ADD COLUMN group_guard BLOB;
             UPDATE store_meta SET v = 2 WHERE k = 'schema_version';",
        )
        .unwrap();
}

/// Whether `sqlite_master` holds an object of `kind` called `name`.
fn has_object(path: &Path, kind: &str, name: &str) -> bool {
    schema_objects(&raw(path)).contains(&(kind.to_owned(), name.to_owned()))
}

/// The removal record's rows, `(origin_store, origin_position)`, in key order.
fn removal_record(path: &Path) -> Vec<(Vec<u8>, i64)> {
    let connection = raw(path);
    let mut statement = connection
        .prepare(
            "SELECT origin_store, origin_position FROM event_removed \
             ORDER BY origin_store, origin_position",
        )
        .unwrap();
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// #483, #484 — a fresh file lands at 3, with the removal record and the
/// trigger that writes it (SY-40, ADR-0110).
#[test]
fn a_fresh_file_is_at_schema_version_three() {
    let db = TempDb::new("fresh-v3");
    let store = SqliteEventStore::open(db.path()).unwrap();
    drop(store);

    assert_eq!(SCHEMA_VERSION, 3);
    assert_eq!(marker(db.path()), 3, "a fresh file is not at version 3");
    assert!(
        has_object(db.path(), "table", "event_removed"),
        "no removal record"
    );
    assert!(
        has_object(db.path(), "trigger", "event_record_removal"),
        "no trigger writes the removal record"
    );
}

/// #483, #484 — migration 3 adds the removal record to a version-2 file on
/// open, raises the marker to 3 in the same transaction, and keeps every row.
/// A second open changes nothing, and `new`, which never migrates, refuses
/// the file until it is opened.
///
/// A row deleted before the migration is not recorded, because nothing was
/// listening; a row deleted after it is, which the last assertion checks
/// through a raw connection, as an operator's `DELETE` would arrive.
#[test]
fn a_version_two_file_migrates_to_three_on_open_and_keeps_its_rows() {
    let db = TempDb::new("migration-3");
    version_2_file(db.path());

    let refused = SqliteEventStore::new(raw(db.path()))
        .expect_err("`new` must refuse a file migration 3 has not reached");
    assert!(
        matches!(
            refused,
            SqliteEventStoreError::SchemaNeedsMigration {
                found: 2,
                required: SCHEMA_VERSION,
                ..
            }
        ),
        "expected SchemaNeedsMigration {{ found: 2, .. }}, got {refused:?}"
    );

    let store = SqliteEventStore::open(db.path()).unwrap();
    drop(store);
    let reopened =
        SqliteEventStore::open(db.path()).expect("a second open of the migrated file must succeed");
    assert_eq!(
        reopened.store_id().to_bytes()[0],
        0x01,
        "the identity survives"
    );
    drop(reopened);

    assert_eq!(marker(db.path()), 3, "the marker was not raised to 3");
    assert_eq!(rows(db.path()), 1, "the legacy row did not survive");
    assert!(has_object(db.path(), "table", "event_removed"));
    assert!(has_object(db.path(), "trigger", "event_record_removal"));
    assert_eq!(removal_record(db.path()), Vec::new(), "nothing was removed");

    raw(db.path())
        .execute("DELETE FROM event WHERE event_type = 'Legacy'", [])
        .unwrap();
    assert_eq!(
        removal_record(db.path()),
        vec![(
            vec![
                0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB,
                0xCD, 0xEF
            ],
            1
        )],
        "the migrated file's trigger did not record the legacy row's identity"
    );
}

/// D-3 — a build refuses a file a newer build has opened, which is what keeps
/// a build that predates the removal record off a version-3 file: it would
/// delete without recording and ingest without consulting the record.
///
/// Green from the start, as the mechanism predates migration 3; it pins the
/// direction of the comparison, because the refusal is the whole upgrade
/// story the CHANGELOG tells.
#[test]
fn a_file_a_newer_build_opened_is_refused() {
    let db = TempDb::new("newer-build");
    drop(SqliteEventStore::open(db.path()).unwrap());
    raw(db.path())
        .execute(
            "UPDATE store_meta SET v = ? WHERE k = 'schema_version'",
            [SCHEMA_VERSION + 1],
        )
        .unwrap();

    let refused =
        SqliteEventStore::open(db.path()).expect_err("a file from a newer build must be refused");
    assert!(
        matches!(
            refused,
            SqliteEventStoreError::UnsupportedSchemaVersion { found, supported }
                if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
        ),
        "got {refused:?}"
    );
}
