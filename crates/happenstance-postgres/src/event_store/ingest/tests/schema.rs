//! The schema version in the database (#579): what a store and `apply` do with
//! a schema that is older than this build, newer than it, or not this crate's.
//!
//! Here, beside the other upgrade tests, because the assertion that matters is
//! made of **every** operation, the ones behind `sync` included.

use core::num::NonZeroUsize;

use happenstance_core::{AppendError, EventStore, Query, ReadOptions, SequencePosition, collect};
use happenstance_sync::{IngestError, IngestGroup, IngestStore, WriteGroupStore};
use sqlx::{Executor as _, PgPool};

use super::{append, event, id, ingest, peer, server, shipped};
use crate::error::PostgresEventStoreError;
use crate::event_store::PostgresEventStore;
use crate::migration::{self, MIGRATION_1, MIGRATION_3, MIGRATION_4, SCHEMA_VERSION};

/// The `INSERT` `0.8.0` sends, frozen: it names no `xact_id`, and so takes
/// migration 1's column default.
const INSERT_FROM_0_8: &str = "INSERT INTO event (position, event_type, data, metadata, tags, \
     origin_store, origin_position, recorded_at, write_group) \
     SELECT p, 'Legacy', '\\x00'::bytea, NULL, '{}', \
     (SELECT v FROM store_meta WHERE k = 'store_id'), p, 1, p \
     FROM (SELECT nextval('event_position_seq') AS p) s";

/// One append as `0.8.0` makes it, on a schema this build may refuse.
pub(super) async fn append_from_0_8(pool: &PgPool) -> SequencePosition {
    let position: i64 = sqlx::query_scalar(&format!("{INSERT_FROM_0_8} RETURNING position"))
        .fetch_one(pool)
        .await
        .expect("0.8.0 appends to its own schema");
    u64::try_from(position)
        .ok()
        .and_then(SequencePosition::new)
        .expect("a sequence value is positive")
}

/// Whether `xact_id` still has a default.
async fn has_the_default(pool: &PgPool) -> bool {
    sqlx::query_scalar(
        "SELECT atthasdef FROM pg_attribute \
         WHERE attrelid = 'event'::regclass AND attname = 'xact_id'",
    )
    .fetch_one(pool)
    .await
    .expect("the catalogue reads")
}

/// Rows in the `event` table, read raw.
async fn rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM event")
        .fetch_one(pool)
        .await
        .expect("the event table counts")
}

/// The version row, read raw.
async fn stored_version(pool: &PgPool) -> Option<Vec<u8>> {
    sqlx::query_scalar("SELECT v FROM store_meta WHERE k = 'schema_version'")
        .fetch_optional(pool)
        .await
        .expect("store_meta reads")
}

/// Leaves the schema as a build that knows one more migration would.
async fn as_a_newer_build_leaves_it(pool: &PgPool) {
    let changed = sqlx::query("UPDATE store_meta SET v = int4send($1) WHERE k = 'schema_version'")
        .bind(i32::try_from(SCHEMA_VERSION + 1).expect("a small version"))
        .execute(pool)
        .await
        .expect("the version row updates")
        .rows_affected();
    assert_eq!(changed, 1, "a migrated schema carries a version row");
}

/// A schema `0.8.0` migrated, holding one event it wrote.
async fn schema_from_0_8() -> PgPool {
    let pool = server::empty_pool().await;
    for migration in [MIGRATION_1, MIGRATION_3, MIGRATION_4] {
        pool.execute(migration)
            .await
            .expect("0.8.0's migrations apply");
    }
    pool.execute(INSERT_FROM_0_8)
        .await
        .expect("0.8.0 appends to its own schema");
    pool
}

/// What each operation answered, on a handle of its own, so that each is that
/// handle's first use of the database.
async fn first_uses(pool: &PgPool) -> Vec<(&'static str, Option<PostgresEventStoreError>)> {
    let new = || PostgresEventStore::new(pool.clone());
    let events = [event("Local", "refused")];
    let incoming = [shipped(id(peer(7), 1), 1, event("Foreign", "refused"))];
    let groups = [IngestGroup::new(&incoming, &[])];
    let page = NonZeroUsize::new(8).expect("non-zero");
    vec![
        (
            "append",
            match EventStore::append(&new(), &events, None).await {
                Ok(_) => None,
                Err(AppendError::Store(error)) => Some(error),
                Err(other) => panic!("append answered {other:?}"),
            },
        ),
        (
            "read",
            collect(EventStore::read(&new(), &Query::all(), ReadOptions::new()))
                .await
                .err(),
        ),
        ("head", EventStore::head(&new()).await.err()),
        (
            "contains_event_id",
            EventStore::contains_event_id(&new(), id(peer(7), 1))
                .await
                .err(),
        ),
        ("store_id", new().store_id().await.err()),
        (
            "ingest",
            match ingest(&new(), &groups).await {
                Ok(_) => None,
                Err(IngestError::Store(error)) => Some(error),
                Err(other) => panic!("ingest answered {other:?}"),
            },
        ),
        ("watermark", IngestStore::watermark(&new()).await.err()),
        (
            "read_groups",
            WriteGroupStore::read_groups(&new(), None, page).await.err(),
        ),
        ("remint_identity", new().remint_identity().await.err()),
    ]
}

/// A schema without the version row is one an older build left: every
/// operation refuses it as needing migration, `apply` brings it up to date
/// with its rows and identity kept, and then every operation works.
///
/// Rejects the build this replaces, which worked against the old schema until
/// it met a missing column.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_schema_from_0_8_is_refused_until_it_is_migrated() {
    let pool = schema_from_0_8().await;
    let identity: Vec<u8> = sqlx::query_scalar("SELECT v FROM store_meta WHERE k = 'store_id'")
        .fetch_one(&pool)
        .await
        .expect("0.8.0 minted an identity");

    for (operation, refusal) in first_uses(&pool).await {
        assert!(
            matches!(
                refusal,
                Some(PostgresEventStoreError::SchemaNeedsMigration {
                    found: None,
                    required: SCHEMA_VERSION,
                })
            ),
            "`{operation}` on a schema with no version row answered {refusal:?}"
        );
    }
    assert_eq!(rows(&pool).await, 1, "a refused operation wrote a row");

    for _ in 0..2 {
        migration::apply(&pool)
            .await
            .expect("this build's migrations apply over 0.8.0's, twice");
    }
    assert_eq!(rows(&pool).await, 1, "the migration kept the log");
    let store = PostgresEventStore::new(pool.clone());
    assert_eq!(
        store.store_id().await.expect("a migrated store").to_bytes()[..],
        identity[..],
        "the migration kept the identity"
    );
    for (operation, refusal) in first_uses(&pool).await {
        assert!(
            refusal.is_none(),
            "`{operation}` after migration: {refusal:?}"
        );
    }
}

/// Every process may run `apply` at start, so many at once all succeed.
///
/// Rejects a migration batch with no lock around it: two take the same tables'
/// locks in different orders, and the server ends one as a deadlock victim.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn applying_from_many_processes_at_once_succeeds() {
    let pool = server::fresh_pool().await;
    let mut applying = tokio::task::JoinSet::new();
    for _ in 0..8 {
        // A pool is a cheap handle; each task needs one of its own to outlive
        // this loop.
        let pool = pool.clone();
        applying.spawn(async move {
            for _ in 0..10 {
                migration::apply(&pool).await?;
            }
            Ok::<_, PostgresEventStoreError>(())
        });
    }
    for applied in applying.join_all().await {
        applied.expect("no apply is a deadlock victim");
    }
}

/// A `search_path` naming no schema fails as the server says it, and not on
/// the guard's own lookups.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn applying_with_no_schema_to_create_in_says_so() {
    let pool = server::empty_pool().await;
    let schema: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&pool)
        .await
        .expect("the pool's schema exists");
    pool.execute(format!("DROP SCHEMA {schema}").as_str())
        .await
        .expect("an empty schema drops");

    let refused = migration::apply(&pool).await;

    let Err(PostgresEventStoreError::Driver(sqlx::Error::Database(error))) = &refused else {
        panic!("the server refuses the first CREATE: {refused:?}");
    };
    assert_eq!(error.code().as_deref(), Some("3F000"), "{error:?}");
}

/// A schema this crate never touched is refused the same way, not as an
/// undefined table.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_empty_schema_is_refused_as_needing_migration() {
    let pool = server::empty_pool().await;
    for (operation, refusal) in first_uses(&pool).await {
        assert!(
            matches!(
                refusal,
                Some(PostgresEventStoreError::SchemaNeedsMigration {
                    found: None,
                    required: SCHEMA_VERSION,
                })
            ),
            "`{operation}` on an empty schema answered {refusal:?}"
        );
    }
}

/// A schema a newer build migrated is refused by every operation, and by
/// `apply`, which changes nothing in it.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_schema_from_a_newer_build_is_refused() {
    let pool = server::fresh_pool().await;
    as_a_newer_build_leaves_it(&pool).await;
    // Something this build's own migration would undo, so that a refusal that
    // came after the statements it guards is seen.
    pool.execute("ALTER TABLE event ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id()")
        .await
        .expect("the default is put back");
    let before = stored_version(&pool).await;

    let mut refusals = first_uses(&pool).await;
    refusals.push(("migration::apply", migration::apply(&pool).await.err()));
    for (operation, refusal) in refusals {
        assert!(
            matches!(
                refusal,
                Some(PostgresEventStoreError::UnsupportedSchemaVersion { found, supported })
                    if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
            ),
            "`{operation}` on a newer schema answered {refusal:?}"
        );
    }
    assert_eq!(rows(&pool).await, 0, "a refused operation wrote a row");
    assert_eq!(stored_version(&pool).await, before);
    assert!(
        has_the_default(&pool).await,
        "a refused `apply` changed the table"
    );
}

/// A handle that has already used the database still refuses to **write** once
/// a newer build has migrated it: the version is read inside every append and
/// every ingest, not once per handle.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_open_handle_stops_writing_when_the_schema_moves_on() {
    let pool = server::fresh_pool().await;
    let store = PostgresEventStore::new(pool.clone());
    append(&store, &[event("Local", "before")]).await;
    as_a_newer_build_leaves_it(&pool).await;

    let appended = EventStore::append(&store, &[event("Local", "after")], None).await;
    assert!(
        matches!(
            appended,
            Err(AppendError::Store(
                PostgresEventStoreError::UnsupportedSchemaVersion { .. }
            ))
        ),
        "{appended:?}"
    );
    let incoming = [shipped(id(peer(7), 1), 1, event("Foreign", "after"))];
    let ingested = ingest(&store, &[IngestGroup::new(&incoming, &[])]).await;
    assert!(
        matches!(
            ingested,
            Err(IngestError::Store(
                PostgresEventStoreError::UnsupportedSchemaVersion { .. }
            ))
        ),
        "{ingested:?}"
    );
    assert_eq!(rows(&pool).await, 1, "a refused write landed");
}

/// A version row that is not four bytes is a damaged schema, reported as one
/// rather than read as an old schema that `apply` would repair.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_version_row_that_does_not_decode_is_a_driver_error() {
    let pool = server::fresh_pool().await;
    pool.execute("UPDATE store_meta SET v = '\\x04' WHERE k = 'schema_version'")
        .await
        .expect("the version row updates");
    let refusal = PostgresEventStore::new(pool).head().await;
    assert!(
        matches!(
            refusal,
            Err(PostgresEventStoreError::Driver(sqlx::Error::Decode(_)))
        ),
        "{refusal:?}"
    );
}

/// Once migrated, the `INSERT` `0.8.0` sends is refused by the server, so a
/// writer left running fails loudly instead of appending outside this build's
/// protocol. The default the upgrade note gives brings it back.
///
/// Rejects a migration that leaves the default in place, under which the old
/// writer's rows land with no error anywhere.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_writer_from_0_8_fails_against_a_migrated_schema() {
    let pool = schema_from_0_8().await;
    migration::apply(&pool)
        .await
        .expect("the migration applies");

    let refused = pool
        .execute(INSERT_FROM_0_8)
        .await
        .expect_err("0.8.0's insert lands on a migrated schema");
    assert_eq!(
        refused
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .as_deref(),
        Some("23502"),
        "a not-null violation: {refused:?}"
    );
    assert_eq!(rows(&pool).await, 1);

    pool.execute("ALTER TABLE event ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id()")
        .await
        .expect("the documented rollback");
    pool.execute(INSERT_FROM_0_8)
        .await
        .expect("0.8.0 writes again after the documented rollback");
    append(
        &PostgresEventStore::new(pool.clone()),
        &[event("Local", "new")],
    )
    .await;
    assert_eq!(rows(&pool).await, 3);
}

/// `apply` refuses a schema holding an unrelated table called `event`, and
/// creates nothing beside it.
///
/// Rejects `CREATE TABLE IF NOT EXISTS event` on its own, which accepts any
/// table of that name and leaves the rest of the log's objects around it.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn apply_refuses_an_unrelated_table_called_event() {
    for unrelated in [
        "CREATE TABLE event (id bigint PRIMARY KEY, title text)",
        // The columns this crate's log shares with half the event tables ever
        // written, without the ones only it has.
        "CREATE TABLE event (position bigint PRIMARY KEY, event_type text NOT NULL, \
         data bytea NOT NULL)",
        "CREATE VIEW event AS SELECT 1 AS id",
    ] {
        let schema = server::fresh_schema_name();
        let pool = server::pool_onto(&schema).await;
        pool.execute(unrelated)
            .await
            .expect("the application's own relation");

        let refusal = migration::apply(&pool).await;
        assert!(
            matches!(
                refusal,
                Err(PostgresEventStoreError::ForeignEventTable { schema: ref named })
                    if *named == schema
            ),
            "{unrelated}: {refusal:?}"
        );
        let tables: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_class c JOIN pg_namespace n \
                 ON n.oid = c.relnamespace WHERE n.nspname = $1 AND c.relkind IN ('r', 'v', 'S')",
        )
        .bind(&schema)
        .fetch_one(&pool)
        .await
        .expect("the catalogue reads");
        assert_eq!(tables, 1, "{unrelated}: a refused `apply` created objects");
    }
}

/// An `event` table further along the `search_path` is not this schema's, and
/// does not stop the log being created in front of it.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_unrelated_table_in_another_schema_on_the_path_is_left_alone() {
    let (ours, theirs) = (server::fresh_schema_name(), server::fresh_schema_name());
    let their_pool = server::pool_onto(&theirs).await;
    their_pool
        .execute("CREATE TABLE event (id bigint PRIMARY KEY)")
        .await
        .expect("the application's own table");
    let pool = server::pool_onto(&ours).await;
    let mut connection = pool.acquire().await.expect("a connection");
    connection
        .execute(format!(r#"SET search_path TO "{ours}", "{theirs}""#).as_str())
        .await
        .expect("both schemas are on the path");

    migration::apply(&mut *connection)
        .await
        .expect("the log is created in the first schema");

    let first: Option<SequencePosition> = PostgresEventStore::new(pool)
        .head()
        .await
        .expect("the log is there");
    assert_eq!(first, None);
}
