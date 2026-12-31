# Upgrading from 0.8 to 0.9

> **Answers:** `how-to` — How do I move my code, and my database, from 0.8 to 0.9?

This page is for you if your project depends on happenstance 0.8 and you want to
move to 0.9. By the end your code will build against 0.9 and, if you store events
in Postgres or Neon, your database will hold the schema 0.9 requires.

**If you use Postgres or Neon, this upgrade needs a stop.** Every process running
0.8 has to be stopped before you migrate the database, and 0.9 is deployed after
it. Read
[Postgres and Neon check the schema version](#postgres-and-neon-check-the-schema-version-h5)
before you plan the release.

## How to use this page

Read only the rows that name something you use. Each change says what broke, what
to change, and why.

| If you | Read |
| --- | --- |
| run a `PostgresEventStore` or `NeonEventStore` | [Postgres and Neon check the schema version](#postgres-and-neon-check-the-schema-version-h5) |
| call `MemoryEventStore::restore` | [restoring a snapshot can fail](#restoring-a-snapshot-can-fail-h4) |
| sync a `SqliteEventStore` | [a syncing SQLite store waits for the disk](#a-syncing-sqlite-store-waits-for-the-disk-h3) |
| wrote an `IngestStore` of your own | [a guard that names a position is not kept](#a-guard-that-names-a-position-is-not-kept-h1-h2) |

Each heading ends with a bracketed id, such as **[H1]**. That is the row for
this change in the `0.9.0` trace table, at the end of the
[`CHANGELOG.md`](../CHANGELOG.md) section for this release.

About the code on this page: the block tagged `rust` is compiled and run against
this release by the project's build. Blocks tagged `text` or `sql` are not,
because this page does not link the database adapters.

## Postgres and Neon check the schema version **[H5]**

**What changed.** The database now records which version of the event log's
schema it holds, and a store refuses to work against any other. 0.9 writes
version 4. A store that finds an older schema, or one from 0.8, which recorded no
version, fails with `SchemaNeedsMigration`. One that finds a newer schema fails
with `UnsupportedSchemaVersion`. The migration also makes every write from 0.8
fail, so that a 0.8 process you forgot about cannot write alongside 0.9.

**What to do, in this order.**

1. **Stop every 0.8 process that uses the database**, the ones that only read
   included. A 0.8 reader keeps running against the migrated schema, and
   nothing tells it that the schema has moved on.
2. **Migrate the database.** On Postgres:

   ```text
   happenstance_postgres::migration::apply(&pool).await?;
   ```

   On Neon, send one request through your transport. It carries every migration
   for the event log, so it replaces the separate requests you sent before:

   ```text
   let response = transport
       .round_trip(happenstance_neon::migration::event_log_request(&config))
       .await?;
   // Any status but 2xx changed nothing.
   assert!(response.is_success());
   ```

   Both are safe to run twice, and both run in one transaction, so a failure
   leaves the schema as it was. If you apply the SQL files with a tool of your
   own on Postgres, the new one is `migrations/0005_schema_version.sql`.
3. **Let every database role that uses the store read `store_meta`.** A role that
   only read events did not need this in 0.8, and without it 0.9 fails with
   SQLSTATE `42501`:

   ```sql
   GRANT SELECT ON store_meta TO my_reader;
   ```

   On Neon, name the meta table as your `NeonConfig` does.
4. **Deploy 0.9.**

The store never migrates by itself. A store that was refused works again on its
next call, once the migration has run.

**What it costs.** The migration takes a brief exclusive lock on the event table
and rewrites no rows. The check adds no round trip to an append on either store.
On Postgres, the first operation on a new store handle that is not an append sends
one extra query. On Neon the check is part of each statement.

**If you need to go back to 0.8**, stop every 0.9 process first, then give the
`xact_id` column its default back. This changes no rows:

```sql
ALTER TABLE event ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id();
```

On Neon, name the event table as your `NeonConfig` does. Run the migration again
before you return to 0.9.

**If you restore a backup taken under 0.8**, migrate it before 0.9 uses it, then
re-mint its identity as you would for any restore. The order matters on Postgres,
where `remint_identity` also checks the version.

**One new refusal on Postgres.** `migration::apply` returns `ForeignEventTable`
when the schema already holds something called `event` that is not this library's
table. 0.8 failed there too, naming a missing column. Give the event log a schema
of its own, first on the pool's `search_path`.

## Restoring a snapshot can fail **[H4]**

**What changed.** `MemoryEventStore::restore` returns
`Result<Self, InvalidSnapshot>`, where it returned `Self`. It refuses a snapshot
whose positions do not strictly increase. Gaps are still accepted.

**What to change.** Add a `?`:

```rust
# use happenstance_core::{Event, EventStore, MemoryEventStore};
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let store = MemoryEventStore::new();
store.append(&[Event::new("Issued", &b"{}"[..])?], None).await?;

let reopened = MemoryEventStore::restore(store.store_id(), store.snapshot())?;

assert_eq!(reopened.snapshot(), store.snapshot());
# Ok(())
# }
```

**Why.** It used to accept such a snapshot in silence, and then gave the next
event a position that was already taken.

## A syncing SQLite store waits for the disk **[H3]**

**What changed.** With `happenstance-sqlite`'s `sync` feature on, every commit now
reaches the disk before the append returns (`synchronous = FULL`). Without `sync`
nothing changes.

**What to change.** Nothing, if you open the store with `open`. If you build it on
a connection of your own, with `new` or `open_on`, set `synchronous = FULL` on that
connection yourself. Expect each append to take about one disk sync longer.

**Why.** After a power cut, a device could lose an event another store already
held, then reuse its identity for a different event. The other store dropped the
new event as a duplicate.
[ADR-0122](../.kb/decisions/0122-a-replicating-sqlite-store-syncs-every-commit.md)
has the measurements.

## A guard that names a position is not kept **[H1]** **[H2]**

**What changed.** When a store ingests a group of events whose guard carries an
`after` position, it keeps the events and drops the guard. The position was
assigned by the store the events came from, and means nothing in this one.

**What to change.** Nothing, if you use a store this project ships. If you wrote
your own `IngestStore`, record `IngestGroup::kept_guard()` instead of the group's
guard. The sync conformance suite now checks this, and also checks that a peer
can resume after its handle is dropped, so a suite that passed under 0.8 can fail.
Pin `happenstance-sync-testkit` to an exact version.
