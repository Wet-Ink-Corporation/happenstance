# Upgrading from 0.8 to 0.9

> **Answers:** `how-to` — How do I move my code, and my database, from 0.8 to 0.9?

This page is for you if your project depends on happenstance 0.8 and you want to
move to 0.9. By the end your code will build against 0.9, and you will know which
of your stores behave differently once it is deployed.

**If you use Postgres or Neon, this upgrade needs a stop.** Every process running
0.8 has to be stopped before you migrate the database, and 0.9 is deployed after
it. Read
[Postgres and Neon check the schema version](#postgres-and-neon-check-the-schema-version-h9)
before you plan the release.

0.9 is the last breaking release before 1.0. Four changes can stop code from
compiling: restoring an in-memory store can now fail, the Durable Object store
moves to `worker` 0.10, two sync result types are no longer `Copy`, and the error
for an unreadable sync message has new fields. The others compile unchanged and
change what a store does, so check for them by hand.

## How to use this page

Read the sections in the table that apply to you. Each says what changed and
what to do.

| If you | Read |
| --- | --- |
| run a `PostgresEventStore` or `NeonEventStore` | [Postgres and Neon check the schema version](#postgres-and-neon-check-the-schema-version-h9) |
| call `MemoryEventStore::restore` | [restoring a memory store can fail](#restoring-a-memory-store-can-fail-h4) |
| use `happenstance-cloudflare` | [the Durable Object store needs a newer `worker`](#the-durable-object-store-needs-a-newer-worker-h5) |
| use `happenstance-sqlite` with its `sync` feature | [a SQLite store that syncs waits for the disk](#a-sqlite-store-that-syncs-waits-for-the-disk-h3) |
| sync a store that could be restored from a backup, or keep an `Ingested` or `Stepped` value | [a reused identity is reported](#a-reused-identity-is-reported-h7) |
| handle sync errors yourself, or write your own transport | [a newer message version parks the edge](#a-newer-message-version-parks-the-edge-h14) |
| read write groups back after an ingest | [a guard with an `after` is not kept](#a-guard-with-an-after-is-not-kept-h1) |
| copied a counting projection from the documentation | [a total kept on `self` is wrong after a restart](#a-total-kept-on-self-is-wrong-after-a-restart) |
| commit a checkpoint as `Rebuilding` yourself | [the runner refuses a rebuild in progress](#the-runner-refuses-a-rebuild-in-progress-h16) |
| keep your own `Cargo.lock` | [raised dependency floors](#raised-dependency-floors) |
| test decisions with `happenstance::testing` | [a unit test refuses what `commit` refuses](#a-unit-test-refuses-what-commit-refuses-h17) |
| mount a conformance suite | [the testkits](#the-testkits-h2) |

Each heading that names a breaking change ends with a bracketed id, such as
**[H1]**. That is the row for this change in the
[`0.9.0` trace table](../CHANGELOG.md#090-trace), which gives the decision behind
it.

About the code on this page: blocks tagged `rust` are compiled and run against
this release by the project's build. Blocks tagged `text` or `sql` are not
compiled, because this page does not link the database adapters.

## Postgres and Neon check the schema version **[H9]**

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
   If you sync from this database, also wait until every transaction that was open
   when the last writer stopped has ended, in any database on the server. Until
   then a sync can read part of a batch 0.8 wrote and never return for the rest.
   This lists the ones still open:

   ```sql
   SELECT pid, datname, xact_start FROM pg_stat_activity WHERE backend_xid IS NOT NULL;
   ```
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

**Appends lock differently on Postgres and Neon.** This fixes two defects in 0.8:
a read model could permanently miss an event, and a concurrent write could get
past an append condition. An append with a condition now waits for other writers of the tag it
names, or of the event type if it names no tag, where it used to run
`SERIALIZABLE` and retry. Four things may need a change:

- **Your own writes.** An `INSERT` into `event` from your own SQL has to become a
  call to `event_append`, or to the functions it is made of, in the order the
  comments in `migrations/0005_schema_version.sql` give. Anything else can hide an
  event from a reader or get past an append condition. Stop every writer before
  you run an `UPDATE` on `event`.
  [Both calls are written out below](#writing-events-from-your-own-sql).
- **Very wide batches.** A batch with more than about 30 different tags and event
  types waits for every other writer, and they wait for it. The limit is half your
  server's `max_locks_per_transaction`, so you can raise it.
- **A `lock_timeout`.** If you set one and it runs out, the append returns
  `AppendError::Busy` and has written nothing. Retry it as you already do.
- **Privileges.** If your database takes `EXECUTE` away from `PUBLIC`, grant it to
  every role that reads or writes the log, on `event_settled`, `event_take_keys`,
  `event_draw`, `event_write`, `event_append` and `event_begin_ingest`.

Many writers racing for one tag now queue. If your conditions name only event
types, add a tag to them, or every writer of those types waits in one line.

On Neon the functions are named after your event table and live in your schema, as
your `NeonConfig` names both. There is no `event_write`: rows of your own go
through `event_append`. `NeonConfig::isolation` and
`NeonEventStore::SERIALISATION_ATTEMPTS` no longer do anything. An append that
waits is also under your transport's own timeout, which should be longer than your
longest wait.

### Writing events from your own SQL

On Postgres, one event with the tag `desk:7`, written at `READ COMMITTED`:

```sql
SELECT violated, last FROM event_append(
    4,                                      -- the schema version you wrote this for
    '{}', NULL, '{}',                       -- no append condition
    '{Noted}',                              -- one event type per event
    ARRAY[convert_to('hello', 'UTF8')],     -- one payload per event
    ARRAY[NULL]::bytea[],                   -- one metadata value per event
    '{desk:7}', '{1}', '{1}',               -- every tag; each event's first and last
    (extract(epoch FROM clock_timestamp()) * 1000)::bigint
);
```

The two tag arrays cut the list of tags up by event. An event with no tag has a
last that is one less than its first.

On Neon, the events are one JSON array. `t` is the type, `d` and `m` are the
payload and metadata in base64, and `g` is the tags:

```sql
SELECT identified, violated, last FROM <schema>.<event table>_append(
    4,
    '{}', NULL, '{}',
    '[{"t": "Noted", "d": "aGVsbG8=", "m": null, "g": ["desk:7"]}]'
);
```

`last` is the last position written. If it is `NULL`, nothing was written.

**Rebuild your read models once**, after the upgrade, if they must be
complete. The fix stops a model from missing events. It cannot tell you which ones
a model already missed. [Rebuild a read model](rebuild-a-read-model.md) shows how.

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

## Restoring a memory store can fail **[H4]**

**What changed.** `MemoryEventStore::restore` returns
`Result<Self, InvalidSnapshot>`, not `Self`. It refuses events whose positions
do not strictly increase. In 0.8 it accepted them, and the next append could
reuse a position and an identity the store had already given out.

**What to change.** Add a `?`. Gaps are fine, and a snapshot taken from a store
always restores, so the error means that something reordered the events on the
way: a backwards read passed in as it came, for example. The program below shows
both:

```rust
use happenstance::{Event, EventStore, InvalidSnapshot, MemoryEventStore};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn core::error::Error>> {
    let store = MemoryEventStore::new();
    for _ in 0..2 {
        store.append(&[Event::new("Issued", &b"{}"[..])?], None).await?;
    }

    let reopened = MemoryEventStore::restore(store.store_id(), store.snapshot())?;
    assert_eq!(reopened.snapshot(), store.snapshot());

    let mut backwards = store.snapshot();
    backwards.reverse();
    let refused = MemoryEventStore::restore(store.store_id(), backwards);
    assert!(matches!(refused, Err(InvalidSnapshot::PositionNotIncreasing { .. })));
    Ok(())
}
```

## The Durable Object store needs a newer `worker` **[H5]**

**What changed.** `happenstance-cloudflare` depends on `worker` 0.10, was 0.8.5.
No function of ours has a new name or new parameters, but its public API takes
and returns `worker`'s types, and 0.8's are not 0.10's.

**What to change.** In your application's manifest, not compiled here:

```text
[dependencies]
worker = "0.10"
happenstance-cloudflare = "0.9"
```

Then:

- **If you pin `worker-build`, move it to 0.10.0.** If you pin
  `wasm-bindgen-cli`, it must be 0.2.131 or later, and match the `wasm-bindgen`
  in your lockfile.
- **If you build an ingest store from the object's state**, pass
  `state.as_raw()`. You no longer take the state apart and put it back. Not
  compiled here:

```text
let store = CloudflareIngestStore::from_object_state(state.as_raw())?;
```

- **If your object relied on surviving a Rust panic, check it.** Under 0.10 a
  panic ends the whole isolate, where 0.8 rebuilt the WebAssembly instance. That
  is `worker`'s change, and other objects in the same isolate restart too.

The stored data does not change, so an object opened by 0.9 can still be opened
by 0.8.

The `send_shape` module has left the documentation. It holds this crate's own
compile checks and was never meant for you. It still compiles, and it can go in
any later release.

You will also see smaller bills, with nothing to change. Reading a long log now
bills for the rows it returns rather than for its whole result once per page, and
an append whose condition carries an `after` bills only for what landed since.

## A SQLite store that syncs waits for the disk **[H3]**

This applies only if you turned on `happenstance-sqlite`'s `sync` feature.
Without it nothing changes.

**What changed.** Every connection the store opens runs `synchronous = FULL`,
was `NORMAL`. Under `NORMAL` a power cut could take back an event that a peer
already held. The store then gave the same identity to its next event, and the
peer dropped that event as a duplicate while the edge reported itself in sync
([ADR-0122](../.kb/decisions/0122-a-replicating-sqlite-store-syncs-every-commit.md)).

**What to change.**

- **Expect each append to cost about one disk sync more.** That is well under a
  millisecond on a good SSD and more on a phone or an SD card. To keep the cost
  down, append several events in one batch: a batch is one commit.
- **If you open the connection yourself** and pass it to
  `SqliteEventStore::new` or `open_on`, set the pragma yourself. Neither has ever
  changed a connection you own. Not compiled here:

```text
connection.pragma_update(None, "synchronous", "FULL")?;
connection.pragma_update(None, "fullfsync", "ON")?;   // Apple platforms only
```

Upgrading does not repair a device that already lost events this way. If one of
your devices lost power while it was syncing under an earlier release, compare
its log with the central store's.

## A reused identity is reported **[H7]**

This applies only if you use `happenstance-sync`.

**What changed.** A store that goes back past events it has already synced, as a
restored backup does, gives their identities to its next events. In 0.8 each side
skipped the other's event as a duplicate and the edge reported itself in sync. In
0.9 the event is still skipped, the call still succeeds and `is_synced` has not
changed, but the clash is listed in `Ingested::diverged`, and in
`edge.status().diverged` for the clashes that edge's own pulls have met
([ADR-0124](../.kb/decisions/0124-a-reused-identity-is-reported-not-refused.md)).

**What to change.**

- **Read `edge.status().diverged` after a step.** Anything in it is an event the
  two sides disagree about, and it will not sync by itself.
  [Sync a device](sync-a-device.md) says what to do with one, under *When a
  device's file goes back*.
- **If the compiler says a value was moved**, `Ingested` and `runner::Stepped`
  are no longer `Copy`, because they can carry a list. Borrow the value, or
  `clone()` it where you use it twice.

## A newer message version parks the edge **[H14]**

This applies only if you use `happenstance-sync` and look at its errors yourself.
Peers on 0.6 to 0.9 all use the same message version, so nothing changes between
them today.

**What changed.** A build now states the range of message versions it reads,
`wire::OLDEST_FORMAT_VERSION` to `wire::FORMAT_VERSION`. The range is version 3
alone. A message in a newer version is class `Park`, was `Stop`: it can be read
once the side that is behind is upgraded. A message older than the range is still
`Stop`
([ADR-0125](../.kb/decisions/0125-a-build-reads-a-range-of-wire-versions.md)).

**What to change.**

- **If you match on `WireError::UnsupportedFormatVersion`**, it has `oldest` and
  `newest` where it had `supported`.
- **If your transport turns a class into an HTTP status**, a newer version is now
  answered as you answer `Park`, 422 in our guide, and no longer as `Stop`.
- **When a later release changes the message version, upgrade central first.**
  [Sync a device](sync-a-device.md#upgrade-central-first) says why.

## A guard with an `after` is not kept **[H1]**

This applies only if you read write groups back with
`WriteGroupStore::read_groups`, or wrote your own `IngestStore`.

**What changed.** A replicated group can carry the condition it was written
under. If any part of that condition has an `after`, the receiving store now
records the group with no guard. An `after` is a position in the sender's log
and means nothing in the receiver's
([ES-29](../spec/SPECIFICATION.md#es-29--after-is-store-local)).
The events still land, and nothing is compensated.

**What to change.** Code that expects a guard on every ingested group must
accept `None`. In an `IngestStore` of your own, store what
`IngestGroup::kept_guard` returns instead of the guard you were handed. A
condition you append locally was already recorded without a guard, so only groups
from another implementation were ever affected.

## The runner refuses a rebuild in progress **[H16]**

This applies only if your code commits a checkpoint with `Authority::Rebuilding`
through `ProjectionStore`. The runners never write one.

**What changed.** `run_projection` and `run_fan_out` return
`ProjectionError::Rebuilding` for such a checkpoint, and write nothing. In 0.8
they resumed it and marked it `Live`, so a half-built view said it was ready
after one chunk.

**What to change.** When your rebuild is finished, commit an empty batch at the
same position with `Authority::Live`. The next run resumes after it. To give the
rebuild up instead, [reset the view](rebuild-a-read-model.md#reset-the-view).

## A total kept on `self` is wrong after a restart

This is not a change in the library. The 0.8 documentation taught it, so check
your code for it.

**What to look for.** A projection that adds to a field of its own, such as
`self.sold += 1`, and writes that field as the read model. After a restart the
field starts at zero and overwrites the stored total. After a retried chunk it
counts an event twice. Neither is reported.

**What to change.** Write one row per event, keyed by `Delivered::id`, and count
the rows, or keep the total in the read model and read it back through your
batch. Then [rebuild the view](rebuild-a-read-model.md), because the total it
holds may already be wrong.

## A unit test refuses what `commit` refuses **[H17]**

This applies only if you use `happenstance::testing` in your tests.

**What changed.** `testing::given(..).when(..)` now checks what your decision
returned as `commit` does. An event outside the decision's boundary is
`CommandError::OutsideBoundary`, and one that cannot be encoded as JSON is
`CommandError::Encode`. In 0.8 both passed the test and failed the first real
command.

**What to change.** A test that turns red has found a decision that `commit`
would refuse, so fix the decision. The usual cause is an event whose `tags` leave
out one that its model is scoped by.

## Raised dependency floors

**What changed.** `worker` 0.10 needs newer versions of five common crates, and
the workspace declares each floor once, so every adapter carries them.

| Crate | Was | Is |
| --- | --- | --- |
| `serde` | 1.0.194 | 1.0.230 |
| `serde_json` | 1.0.140 | 1.0.157 |
| `bytes` | 1.10 | 1.12 |
| `futures-core` | 0.3.31 | 0.3.34 |
| `tokio` | 1.38 | 1.55 |

**What to change.** Run `cargo update` for any of them your lockfile holds back.
With `tokio` 1.55, a Postgres pool that outlives the runtime it was opened on
fails at once where it used to hang. Keep that runtime alive as long as the pool.

## The testkits **[H2]**

This applies only if you maintain an adapter.

**What changed.** Both testkits gain rules, which can turn a passing adapter red.
In `happenstance-testkit`'s concurrency family:

- `a_guard_holds_against_a_concurrent_unconditional_append` and
  `a_guard_holds_against_a_one_way_overlap` **[H12]** fail a store whose condition
  holds only against other conditional appends.

In its event store suite:

- `a_stopped_writer_never_lands_beneath_an_observed_position` **[H13]** fails a
  store that shows an event beneath one a reader has already passed. It reports a
  skip until your fixture supports `STOPPED_WRITER`. Support it if two of your
  store's writers can be at work at once.
- `a_fixture_that_trails_its_own_appends_can_settle` **[H15]** fails a fixture that
  declines `READ_YOUR_OWN_WRITES` and leaves `settle_frontier` as provided. Such a
  run used to be green because most of its rules had been skipped. Override
  `settle_frontier` to wait until a read shows every row your store holds, and
  answer `Settled::Visible`.

In its projection suite:

- `a_large_position_is_kept_exactly` **[H18]** fails a store that rounds or refuses
  a checkpoint position near `i64::MAX`. The typed runner writes one in its first
  commit, so such a store passed the suite and then failed there. Keep the position
  as a 64-bit integer, or as text where the platform's only number is a double.

In `happenstance-sync-testkit`:

- `wire_condition_with_after_is_refused` fails a store that keeps or evaluates a
  guard with an `after`.
- `a_reused_identity_is_skipped_and_reported` **[H8]** fails a store that skips a
  reused identity without reporting it, which every 0.8 store did.
- `a_guard_holds_against_a_concurrent_ingest` **[H12]** fails a store that admits a
  guarded append beside an ingest its guard forbids.
- `resume_survives_a_dropped_peer_handle` fails a peer that remembers a reader's
  place in the handle rather than in the token it gave out.

**What to change.** Fix the store or the peer, as
[the section on guards](#a-guard-with-an-after-is-not-kept-h1) shows for the
first. Pin each testkit exactly (`=0.9.0`), because a new rule is a minor release
for it.

Also, a skipped rule now prints its `SKIP` line on `stderr`, where a plain
`cargo test` shows it. If a CI step of yours searches the output for those lines,
add `2>&1`.
