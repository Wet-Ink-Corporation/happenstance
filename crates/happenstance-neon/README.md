# happenstance-neon

The [Neon](https://neon.tech) serverless-Postgres event store and projection
store adapters for
[happenstance](https://github.com/Wet-Ink-Corporation/happenstance) — a
storage-agnostic event sourcing library built on the
[Dynamic Consistency Boundary specification](https://dcb.events/specification/).

New to happenstance? [The happenstance guide](https://wet-ink-corporation.github.io/happenstance/)
explains event sourcing and dynamic consistency boundaries from the beginning,
with programs you can run.

[![Buy me a coffee](https://img.shields.io/badge/buy%20me%20a%20coffee-support-yellow?logo=buymeacoffee&logoColor=black)](https://buymeacoffee.com/ryanbritton)

> **Status: conformant, and on crates.io since `0.2.0`.** Up to `0.3.2` two rules
> lost a race intermittently against a live Neon endpoint; from `0.4.0` a
> read-settlement fence closes it, within one transport — see *ES-11, and the
> fence that meets it*, below. Up to `0.8.0` two other defects were open: see
> *Fixed in 0.9.0*.

## Fixed in 0.9.0

Two defects in every release up to `0.8.0`:

- **A read could miss an event that appeared later at a lower position**
  ([#570](https://github.com/Wet-Ink-Corporation/happenstance/issues/570)). A projection
  that had checkpointed past it never saw it. **Rebuild any read model that must
  be complete**, once, after you upgrade: the fix does not bring back what a model
  already missed.
- **An append condition did not see every concurrent writer**
  ([#571](https://github.com/Wet-Ink-Corporation/happenstance/issues/571)). A conditional
  append could commit beside an unconditional append, or an ingest, that should
  have made it fail. If a rule must never have been broken, check your log for it.

## Which crate do I want?

- **Writing an application?** Use [`happenstance`](https://crates.io/crates/happenstance),
  and reach for this crate only to choose where the events live.
- **Talking to Postgres over a normal connection?**
  [`happenstance-postgres`](https://crates.io/crates/happenstance-postgres) is
  almost certainly what you want. Use this crate when you *cannot* hold a
  connection.
- **Writing your own adapter?** Read this one for what a port looks like when
  every affordance is taken away, then measure yours against
  [`happenstance-testkit`](https://crates.io/crates/happenstance-testkit).

## What makes this different from `happenstance-postgres`

Neon's `/sql` endpoint is reached over one-shot HTTPS. There is:

- **no connection** — nothing to hold, nothing to pool;
- **no interactive transaction** — you cannot read a result and decide what to
  send next inside the same transaction;
- **no cursor** — a response either arrived whole or did not, under a hard
  **64 MiB** ceiling. A long read is a request per page instead.

Everything `happenstance-postgres` leans on is unavailable. That is the point:
this crate exists to sit at the far end of the transport axis and find out which
of the contract's promises survive there.

The one thing the endpoint does offer beyond a single statement is a
**non-interactive batch**: an array of statements run server-side inside one
`BEGIN`/`COMMIT` at a chosen isolation level. Every capability limit this crate
records comes from that one sentence.

## The transport is yours

```toml
happenstance-neon = "1.0.0-rc.1"
happenstance-neon = { version = "1.0.0-rc.1", features = ["projection-store"] }
```

**This crate owns no socket.** `SqlTransport` takes the whole request by value,
returns the whole response buffered, and says when earlier reads are answered
(`ReadLedger` does the bookkeeping); you supply the implementation. That is
deliberate: a real client on the host drags in a TLS stack, and on `wasm32-unknown-unknown` the only way out of the sandbox is the
host's `fetch`. Those are two different clients and neither is what this crate is
for. `NullTransport` ships in-tree and fails every round trip.

The crate compiles for **both** the host and `wasm32-unknown-unknown`, and
implements the **bare** `EventStore` flavour so that one source file serves both.

## ES-11, and the fence that meets it

Up to `0.3.2`, `read_result_is_stable_under_concurrent_append` and
`query_items_share_one_snapshot` failed **intermittently**, always in the same
direction: the read saw an event appended after it was issued. It was a
**network race**: a read and an append are two independent requests to a pooled
proxy, and nothing ordered one backend's snapshot against another backend's
commit. ES-11 asks for an order *the store itself honours* (ADR-0061), and spawn
order at the client is not one.

**From `0.4.0` the order is the read's answer.** `SqlTransport::reads_settled`
is a required method, and `NeonEventStore::append` waits on it, once, before it
sends anything: it resolves when every read-only request the same transport
dispatched earlier has been answered. An answer follows the statement's
execution, so the read's snapshot precedes the append's commit. Measured against
the live endpoint (ADR-0087): 172 of 1,500 trials of the racing shape red
without the fence, 0 of 1,500 with it, and both rules green in every attempt.
ES-11 and ES-12 are `[FROZEN]` on that record.

**If you write a transport**, its obligations are on the trait: register every
read-only request in a `ReadLedger` *before* `round_trip` returns, and settle it
from whatever drives your I/O — a spawned task on the host, a `fetch` promise's
callback on `wasm32` — **never** from polling `round_trip`'s future. A transport
whose I/O advances only while that future is polled deadlocks an append behind a
read the caller polled once and set aside. `ReadLedger::settled` is the method's
body; a transport that never sends anything returns a ready future.

**The ordering domain is one transport value.** Stores built over clones of one
transport are ordered; two transports with separate ledgers are not, and no
conformance rule can observe the difference. That is the stated limit of this
crate's ES-11 claim. An append with no read in flight on its transport does not
wait; one that does waits up to one read round trip.

## Things the endpoint does that will surprise you

Each of these was measured against the live service, and each cost a debugging
session:

- **The isolation-level header is honoured on a batch and ignored on a single
  statement.** A conditional append written as one clever CTE therefore runs at
  READ COMMITTED, and two racers both probe empty and both insert. This adapter's
  append is one statement too, but it calls a function that takes locks before it
  reads the condition. See *What it costs a caller* in the crate documentation.
- **`bigint` comes back as a JSON *string*.** Which is a mercy — no `f64`
  precision loss — but it decodes differently from `integer`.
- **An empty `text[]` renders as `[""]`, not `[]`.**
- **`options=-c search_path=…` in the connection string is discarded.** Isolation
  between deployments is schema-qualified identifiers, which is why `NeonConfig`
  carries a schema.
- **A failing statement fails the whole batch**, with a single top-level error
  object rather than a partial result array. That is the atomicity the
  non-interactive batch promises, confirmed rather than assumed.

## Point the projection store at the primary

Give `NeonProjectionStore` a **read-write primary endpoint, never a read
replica**. Its `checkpoint` must reflect every commit the store has
acknowledged, through any handle (PS-38). A read replica can lag the primary,
so it reports an older position, and a runner resuming from it applies events
again that it already committed. No conformance rule can detect this, because
the suite runs against one endpoint, so the obligation is documented rather
than tested.

## Replication: the `sync` feature

```toml
happenstance-neon = { version = "1.0.0-rc.1", features = ["sync"] }
```

`sync` is off by default and is the store's half of replication: it
implements `happenstance-sync`'s `IngestStore` for `NeonEventStore`, and
re-exports the port as `happenstance_neon::happenstance_sync`. The bare
flavour only, as the event store is, so it builds for `wasm32`. The identity
an ingest checks claims against is read from the schema's meta row on every
call, never cached on the handle. It turns on `event-store`, and
`happenstance-core`'s `serde` feature through `happenstance-sync`. It also
implements `WriteGroupStore`, the bare flavour again, which reads the log back
in the writes that made it (#420), and stores the guard an ingested group
arrived under. That makes it a local side for `happenstance-sync`'s runner,
`runner::Edge` (#244), and the far side is the peer below.

### The sync peer: `NeonSyncPeer`

`sync` also brings `NeonSyncPeer`, a `SyncPeer` whose far side is a Neon
store reached over this endpoint (#131). It is the peer that cannot hold a
transaction across a round trip, so it spends exactly **one SQL request per
`pull` and one per `push`**:

- a pull sends the write-group read and the identity read as two statements
  of one read-only `REPEATABLE READ` batch. The group read fetches one row past
  what the page can carry, so `waiting` is decided inside the same request
  (SY-37), and the responder identity (ADR-0104) is read in the same snapshot
  as the page;
- a push sends the ingest's statements, then the watermark and the identity,
  in one `REPEATABLE READ` batch, so the ack confirms what that transaction
  wrote. A push with nothing in it is one read-only request.

```rust,ignore
// Compiled as `NeonSyncPeer`'s doctest; nothing compiles this README.
use happenstance_neon::{NeonConfig, NeonEventStore, NeonSyncPeer, NullTransport};

let peer = NeonSyncPeer::new(NeonEventStore::new(NullTransport::new(), NeonConfig::default()));
```

`StoreSyncPeer` from `happenstance-sync` also works over `NeonEventStore`,
and is what `NeonSyncPeer` is measured against: it asks the store one question
per port method, which costs two HTTP round trips a pull and three a push.
`NeonSyncPeer` sends the same SQL fused into one request. Its token is the
same `StoreResume`, its pages are whole write groups, and a push writes no
compensation, as `StoreSyncPeer`'s do. `new` declares `PeerLimits::minimum`,
which sits inside this store's ceilings; a larger declaration must stay
inside them. The statement ends a page at 8 MiB, or at half of a lower
`max_response_bytes`, so only one write too large for a response of its own
can fail a pull. The bare flavour only,
so it builds for `wasm32`. CI's `live-neon` job runs `sync_peer_conformance!`
on it against the live endpoint, with a replay and a byte-identical round
trip, and the workspace's `harness/sync-round-trip` runs a native SQLite
store through it.

## Upgrading to the write-group schema: migrate, then deploy

This release adds `migration::MIGRATION_3` (`migrations/0003_write_group.sql`):
two nullable columns on the event table, `write_group` and `group_guard`, and a
partial index on the first. They record which rows one append, or one ingested
group with its compensation, wrote together, so a runner and a store peer
forward the log in whole writes (#420). Every `INSERT` this build sends names
`write_group`, so **apply migration 3 to the schema before deploying this build
to any process that writes to it**: send `migration::request(MIGRATION_3,
&config)` after migration 1, as you send migration 1. A build that runs against
a schema without the column fails its first append with an undefined-column
error from the endpoint.

The migration is idempotent. Its `ALTER TABLE … ADD COLUMN`s rewrite no row but
take a brief exclusive lock; its index build blocks writes while it runs, so on a
large table create `<event table>_write_group_idx` with `CREATE INDEX
CONCURRENTLY` first, and the migration then leaves it alone. Rows written before
it read back as groups of one, with no guard; nothing is backfilled. An older
build keeps working against a migrated schema, and writes rows that read as
groups of one.

## Upgrading to the removal record: migrate, then deploy

`0.8` adds `migration::MIGRATION_4` (`migrations/0004_removal_record.sql`),
`migration::removal_trigger_statements` and `migration::removal_record_request`,
which bundles the two. Together they create the **removal
record** (#483, #484, SY-40): a table, `<event table>_removed`, and a
`BEFORE DELETE` row trigger on the event table, `<event table>_record_removal`,
that records the origin identity of every event deleted from the log, by this
crate or by any other client (`psql`, the Neon console, a retention job).
Ingest skips an event whose identity is recorded there and counts it in
`Ingested::skipped`, so a pruned replica that re-pulls, or is re-pushed, what it
pruned neither takes the events back nor refuses its own as
`UnheldOwnIdentity`. An own claim the store never held is still refused (SY-38).

The trigger's function has a `plpgsql` body that `migration::render`'s splitter
would cut in half, so it is built as two whole statements rather than shipped in
the file. `migration::removal_record_request` sends the table and both
statements in one request; send it after migrations 1 and 3:

```rust,ignore
transport.round_trip(migration::removal_record_request(&config)).await?;
```

Do not send `migration::request(MIGRATION_4, &config)` on its own: it creates the
table and no trigger, so every ingest takes the lock and succeeds while nothing
records a removal, and nothing tells you.

Every ingest's request now opens with `LOCK TABLE <event table>_removed IN SHARE
MODE`, so **apply both before deploying this build to any process that
ingests**: against a schema without the table, an ingest fails with an
undefined-table error from the endpoint. Appends and reads do not touch the
record. An older build keeps working against a migrated schema, but its ingest
ignores the record and re-admits what was removed, so upgrade every process that
replicates into the store. Both statements are idempotent; the trigger is
created only when the table carries none of that name.

### Privileges

A role that deletes from the event table needs **nothing** on the record: the
trigger's function is `SECURITY DEFINER`, so its insert runs as the role that
applied the migration. A role that ingests needs `SELECT` and `UPDATE` on the
record, on top of what it held under `0.7`: `SELECT` for the anti-join, and
`UPDATE` because Postgres admits `LOCK TABLE ... IN SHARE MODE` only to a role
holding `UPDATE`, `DELETE`, `TRUNCATE` or, from Postgres 17, `MAINTAIN`. On 17,
`SELECT, MAINTAIN` is the narrower grant, as it writes nothing:

```sql
GRANT SELECT, UPDATE ON <schema>.<event table>_removed TO <ingest role>;
```

### A session holding a `DELETE` holds every ingest

The lock makes a removal and an ingest wait for each other rather than race,
and Postgres' default `lock_timeout` is `0`, which waits for ever. So a `psql`
session that runs a `DELETE` on the event table inside a transaction and leaves
it open stops every ingest into the store until it commits or rolls back. Set a
`lock_timeout` on the role your connection string names, for example
`ALTER ROLE <ingest role> SET lock_timeout = '5s'` (the `/sql` endpoint holds no
session, so a role or database setting is the only one that reaches it). An
ingest that gives up then fails with SQLSTATE `55P03`, which this crate
classifies as transient, so the runner retries it rather than stopping the
edge. The crate sets no bound of its own. `TRUNCATE` fires no row trigger, so it records
nothing. Rows deleted before the migration are not recorded either; to record
one by hand, run `INSERT INTO <event table>_removed (origin_store,
origin_position) VALUES ('\x<origin store id, 16 bytes>'::bytea, <origin
position>) ON CONFLICT DO NOTHING`. The record grows by one small row per
removed event and is kept for ever: deleting a row of it lets that identity be
ingested again, so do that only once no peer can offer the event. A branch
reset or a restore brings the record back with the log and the sequence.

## Upgrading to schema version 4: stop, migrate, then deploy

`0.9` adds one request that carries every event-log migration,
`migration::event_log_request`, and it replaces the separate requests the two
sections above describe:

```rust,ignore
let response = transport
    .round_trip(migration::event_log_request(&config))
    .await?;
// Any status but 2xx changed nothing.
```

The database now records its schema version, as `schema_version` in the meta table
(#579), and `migration::SCHEMA_VERSION` is `4`. Every statement this store sends
checks it through a function the migration creates, `<event table>_schema_check`, so
the check costs no round trip and a handle is stopped as soon as a newer build
migrates the database. An older schema, or one from before `0.9`, is refused as
`SchemaNeedsMigration`, and a newer one as `UnsupportedSchemaVersion`.

**Every role that uses the store now needs `SELECT` on the meta table**, one that
only reads events included. It also needs `EXECUTE` on the functions the migration
creates, which Postgres grants to every role unless your database revokes it. They
are `<event table>_schema_check`, `_settled`, `_take_keys`, `_draw`, `_append` and
`_begin_ingest`:

```sql
GRANT SELECT ON <schema>.<meta table> TO <role>;
```

Give each event table a meta table of its own. The version row describes one log, so
two logs that share a meta table would share one number.

**Stop every `0.8` process, readers included, send the request, then deploy this
build.** The migration takes away the default on the event table's `xact_id`, which
no `INSERT` before `0.9` names, so a `0.8` writer that is still running fails with
SQLSTATE `23502` and writes nothing. A `0.8` reader still runs, and nothing tells it
the schema has moved on.

**An `INSERT` of your own into the event table has to become a call to
`<event table>_append`.** Anything else can hide an event from a reader or get past
an append condition (#570, #571). Stop every writer before you run an `UPDATE` on
that table.
[The upgrade guide](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/docs/upgrading-to-0-9.md#writing-events-from-your-own-sql)
has a worked call.

The request is idempotent and all or nothing. Against a schema a newer build has
migrated it fails with SQLSTATE `HS001` and changes nothing. To go back to `0.8`,
stop every newer process and run:

```sql
ALTER TABLE <schema>.<event table> ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id();
```

A branch or a restore made from an older build's database comes back with that
build's schema: send the request, then re-mint as below.

## Re-mint every branch before its first append

A Neon branch is a copy of its parent, so it carries the parent's store identity together with an
older position sequence. A branch that is created, reset or restored, and equally a `pg_restore` or
a point-in-time recovery, would re-issue event identities its parent already issued, and a
replication peer would silently drop the new events as already seen. Stop every writer to the
branch, re-mint it, then resume appends. From code holding a store, that is
`NeonEventStore::remint_identity`. From the tooling that makes branches, run
`happenstance_neon::migration::remint_statement(&config).query`, which for the default
`NeonConfig` is:

```sql
UPDATE "public"."store_meta" SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id' RETURNING encode(v, 'base64') AS store_id
```

No restart is needed: every append reads the identity row inside its own statement, and refuses
with `NeonError::MissingIdentity`, writing nothing, if the row is absent; an ingest refuses the
same way. The platform creates
branches, not this crate, so put the statement in the tooling that does.

## What its conformance fixtures decline

**This release passes [`happenstance-testkit`](https://crates.io/crates/happenstance-testkit)
1.0.0-rc.1 and [`happenstance-sync-testkit`](https://crates.io/crates/happenstance-sync-testkit)
1.0.0-rc.1**. A newer testkit can hold a rule this release has not met.

A rule whose capability a fixture declines still runs, and reports the fixture's stated
reason as a `SKIP` line rather than vanishing from the binary (CF-18). A plain
`cargo test` prints that line (ADR-0113), but only to whoever runs it, so the declines
are listed here too, where a reader choosing this adapter will see them. Every capability
the table does not name is supported.

| Fixture | Capability | Why it is declined |
| --- | --- | --- |
| `NeonFixture` | `READ_YOUR_OWN_WRITES` | The same visibility frontier as `happenstance-postgres` (ADR-0024), reached over HTTP. The named rules wait for the frontier (CF-42), and the model family runs its trailing model |
| `NeonProjectionFixture` | `RESET_REFUSAL` | No call marks a projection protected, so `reset` never returns `Refused`. A gap in scope, not a judgement on the mechanism |

The reasons in full are on the constants in `tests/support/mod.rs`.

## Limits this store enforces

| | |
|---|---|
| `MAX_EVENT_DATA_LEN` | 128 KiB |
| `MAX_TAGS_PER_EVENT` | 128 |
| `MAX_EVENTS_PER_BATCH` | 128 |
| response ceiling | 64 MiB, hard |
| one page of a read | 1,024 events and 8 MiB, or half of a lower `max_response_bytes` |

They are lower than `happenstance-postgres`'s deliberately: payloads travel
base64-encoded inside a JSON body, and the worst case has to stay clear of the
response ceiling in both directions.

## Running its tests

They need a Neon endpoint, and they are `#[ignore]`d so that a machine without
one still has a green build:

```console
NEON_CONNECTION=postgresql://… cargo test -p happenstance-neon --all-features -- --ignored --list
NEON_CONNECTION=postgresql://… cargo test -p happenstance-neon --all-features -- --ignored --show-output --test-threads=1
```

`--test-threads=1` is pool and branch arithmetic, not this adapter's visibility
mechanism: each fixture instance opens its own schema and its rules issue many
requests at once, so a parallel run multiplies the load one branch has to carry.
Visibility is the fixture's `settle_frontier` (CF-42). `pg_snapshot_xmin` is held
back by any open write transaction on the branch, sibling rules of the same run
included, so each rule that reads back its own appends asks the fixture to wait
for the frontier first rather than relying on a quiet branch.

**The counts that used to sit here were a phase-10b bring-up measurement** taken
before three other defects were fixed, and they had drifted out of agreement with
the status line at the top of this page — it said one rule does not pass while
this paragraph said three. The mechanism is the durable part and it is unchanged;
the numbers were not re-measured after the fixes, so they are not restated.

The same frontier is why the conformance fixture declines
`READ_YOUR_OWN_WRITES`. That is a property of the *server*, and distinct from
ES-11 above, which is a property of the *transport* and which the fence meets.
The declension makes the generated model family run a weaker, trailing model
against this store in place of its exact one. It holds each
read to a prefix of what was accepted that never shrinks, and judges each
condition verdict over what the store holds, deferring a verdict it cannot
decide yet. What it gives up is listed on `ops_agree_with_the_model` in
`happenstance-testkit`: chiefly, a write that never becomes visible reads as lag
rather than as a lost write. The named rules that read back their own appends
do not skip for it: each asks the fixture to settle the frontier first (CF-42),
and the fixture waits there until a read shows every row its schema holds.

## Minimum supported Rust version

Rust **1.97.1**, the `rust-version` this crate declares
([ADR-0029](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0029-msrv-raised-to-1-97-1.md)).
After `1.0.0` the floor rises only in a minor release, never a patch; only to a
Rust stable at least six months old on the day that minor ships; and always with
a `CHANGELOG.md` entry naming the old floor, the new one and what forced it
([ADR-0067](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0067-msrv-after-1-0-rises-are-bounded.md)).

Before `1.0.0`, a rise ships in a `0.x` minor, which a `"0.x"` requirement never
resolves across
([ADR-0037](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0037-msrv-becomes-a-promise-at-0-2-0.md)).
From `1.0.0`, what keeps a rise from reaching you is your workspace's resolver,
not this crate's: under `resolver = "3"`, the default for an edition-2024 root,
or with `resolver.incompatible-rust-versions = "fallback"` set, Cargo prefers
the newest version whose `rust-version` your lowest `package.rust-version` (or
your `rustc`, if you declare none) satisfies, and `cargo update` says so by
printing *to latest Rust 1.xx compatible versions* where resolver 2 prints *to
latest compatible versions*. On resolver 2, only your lockfile holds you back.

## Licence

MIT or Apache-2.0, at your option.
