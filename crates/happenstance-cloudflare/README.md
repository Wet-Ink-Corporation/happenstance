# happenstance-cloudflare

The Cloudflare Durable Object event store and projection store for
[happenstance](https://github.com/Wet-Ink-Corporation/happenstance). It turns one
Durable Object into a DCB-compliant event store, writing to that object's own
`SqlStorage` through the same `state.storage().sql()` handle a
`#[durable_object]` class already holds, on `wasm32-unknown-unknown`, inside
Workers.

New to happenstance? [The happenstance guide](https://wet-ink-corporation.github.io/happenstance/)
explains event sourcing and dynamic consistency boundaries from the beginning,
with programs you can run.

[![Buy me a coffee](https://img.shields.io/badge/buy%20me%20a%20coffee-support-yellow?logo=buymeacoffee&logoColor=black)](https://buymeacoffee.com/ryanbritton)

A Durable Object is a single-threaded actor with exclusive ownership of its
storage, which is most of an event store's hard part already decided: there is
one writer, the object's own turn is the transaction, and the consistency
boundary a DCB query describes fits inside an object rather than across a
cluster.

> **Status: conformant, on crates.io since `0.2.0`, and the release
> with the thinnest evidence of the four adapters.** Every
> [`EventStore`](https://docs.rs/happenstance-core) body is real — `migrate`,
> `append`, `head`, `contains_event_id` and `read` all execute SQL against the
> object's storage — and the event-store conformance suite runs against this
> adapter twice: inside the repository's own gate, on `wasm32-unknown-unknown`
> against a `node:sqlite`-backed Durable Object host; and in the `workerd` CI job,
> a sibling of the gate, in a real Durable Object under local `workerd` and again
> on an object deployed to Cloudflare, when that run is started by hand.
>
> **What the version number does and does not cover.** It inherits the
> workspace's version, so the frozen `EventStore` clauses it implements are
> semver-binding here as everywhere. What it is not is *mileage*: the `workerd`
> job is a required check, but a merge waits only for its local run (the deployed
> run is started by hand, and records hibernation without asserting it), and
> nothing in the host test matrix exercises a `wasm32`-only crate.
> The section below says what each run does and does not cover, in the run's
> own terms.

## Use

The adapter is an ordinary library type, so a `#[durable_object]` class holds one
and hands it the storage it already has. Both constructors take the object's
`SqlStorage` — nothing here conjures storage out of nothing, because a real
Durable Object's cannot be. `CloudflareEventStore::new` keeps the log in the
object's own tables; `CloudflareEventStore::namespaced` keeps it in tables under
a `TableNamespace`, so one object can hold several logs that share nothing.

```rust,no_run
use happenstance_cloudflare::{CloudflareEventStore, SqlStorage};
use happenstance_core::{
    AppendCondition, Event, EventStore, Query, QueryItem, ReadOptions, Tags, collect,
    read_decision_model,
};

// `state` is the `State` a `#[durable_object]` class is constructed with.
async fn enrol(state: &worker::State) -> Result<(), Box<dyn core::error::Error>> {
    let store = CloudflareEventStore::new(SqlStorage::new(state.storage().sql()));
    store.migrate()?;

    // "Who is already enrolled on this course?" The query *is* the consistency
    // boundary — there is no aggregate to load.
    let query = Query::from_item(QueryItem::new(
        ["StudentEnrolled"],
        Tags::from_pairs([("course", "c1")])?,
    )?);
    let (enrolled, last_seen) = read_decision_model(&store, &query).await?;

    // Decide from what was read, not from a re-query: this is the whole of the
    // DCB command loop.
    if enrolled.len() >= 2 {
        return Ok(());
    }

    let event = Event::new("StudentEnrolled", &b"{\"student\":\"s1\"}"[..])?
        .with_tags(Tags::from_pairs([("course", "c1")])?);

    // Append only if nothing matching has appeared since that read.
    let condition = AppendCondition::new(query.clone()).after_every_guard_opt(last_seen);
    let appended = store.append(&[event], Some(&condition)).await?;

    // The store assigns positions and the caller reads them back rather than
    // assuming them: the specification permits gaps, and this adapter leaves one
    // whenever a batch is discarded.
    let replayed = collect(store.read(&query, ReadOptions::new().from(appended))).await?;
    assert_eq!(replayed.last().map(|event| event.position), Some(appended));

    Ok(())
}
```

That block is compiled by this repository's gate, through
`#![cfg_attr(doctest, doc = include_str!("../README.md"))]` on the crate root: a
README example that does not compile is worse than no example, because it is the
first thing a reader tries. It is marked `no_run` for one honest reason — every
`worker` binding resolves to a stub that panics off-target, so an example that
*ran* on the host would be exercising `wasm-bindgen`'s stub rather than a Durable
Object.

To commit events together with rows of your own, call
`CloudflareEventStore::append_sync` inside the object's `transactionSync`. Its
documentation carries the example, and what a rollback does to the position it
returned.

## What the conformance suite ran against this adapter, and what it did not

Not "passes the DCB conformance suite". What is true is narrower and more useful,
and every qualifier below is one the run itself prints or the fixture itself
declares, so it can be diffed rather than believed.

**The event-store family runs in full, on the target, inside the gate.** The
adapter's conformance target is three lines of
`happenstance_testkit::event_store_conformance!` over a `CloudflareFixture`, and
the gate executes it on `wasm32-unknown-unknown` under `wasm-bindgen-test-runner`.
The rule set is not a list this crate keeps: the macro expands the suite's own
enumeration, and the gate asserts every name that enumeration declares out of the
compiled target's `--list` before the run starts.

**It is not `workerd`.** What the rules execute against is a
`DurableObjectState`-shaped host shipped in this crate, backed by Node's own
`node:sqlite` and reached through `worker`'s real `wasm-bindgen` externs —
`worker::State::from(…)` → `state.storage().sql()` → `worker::SqlStorage::exec`,
with real SQLite underneath. The *adapter* is unmodified; what is doubled is the
runtime. So there is no isolate, no eviction, no hibernation, no event loop
re-entering the object mid-`await`, and no row or database ceiling; it does
take `workerd`'s four statement limits, which the shim sets when it opens.

**`workerd` runs them too, outside the gate.** The `workerd` CI job, a sibling of
the gate, runs every rule in a real Durable Object through `harness/workerd`.
It runs under local `workerd` and again on an object deployed to Cloudflare
when that run is started by hand. That covers the isolate, the I/O gate and the platform's row and length limits, which
the shim does not take. Its statement limits are far tighter than SQLite's
defaults: 5 compound-`SELECT` terms, 100 bound parameters, and 100,000 bytes of
statement (`experiments/durable-object-limits`). To give each fixture instance its
own log inside one object, the harness uses `CloudflareEventStore::namespaced`.

Eviction and hibernation are exercised there too, by rules that span a restart
rather than a request. Five rules write before the object restarts and assert
after it: acknowledged writes are read back under the `EventId`s they were read
under before, `head()` is the last acknowledged position, the next append lands
above every earlier position with the whole log still there, and an append
condition captured before the restart still binds. The restart is an eviction
driven from the runner between two requests, and a hibernation through
`workerd`'s own 10-second inactivity timer with a hibernatable WebSocket carried
across. Three named wrong stores fail them only when the restart happens: one
keeps its log in the object instance, one resumes from a high-water position
cached in the instance, and one mints its store identity per instance, so its
events come back under new `EventId`s. The whole family also runs on an object
evicted after its logs were created. An idle object holding the store, with or
without a partly read stream, is evicted by that same timer, while the same
object with a pending timer is not: the store keeps nothing pending that would
hold an idle object open. On the deployed object the hibernation and idle cells
are recorded rather than asserted, because nothing pinned here documents
Cloudflare's timing. What a local eviction does not reach is state in the
isolate's globals, because it tears down the object and leaves the wasm instance
standing.

**What its conformance fixture declines.** A rule whose capability a fixture declines still runs and reports the fixture's
stated reason as a `SKIP` line rather than vanishing from the binary (CF-18).
`CloudflareFixture` declines three capabilities, so the conformance run prints a
`SKIP` line for each rule that needs one. Every reason below is the fixture's own
words, and `tests/publish_readiness.rs` holds each of them to the constant in
`tests/support/mod.rs`. The `SKIP` lines from `tests/fixture_contract.rs` come from
a deliberately declining fixture, a control for the reporting channel, and are not
this adapter's result.

| Capability | This fixture | Why, or what it buys the run |
| --- | --- | --- |
| `SECOND_HANDLE` | supported | two handles onto one object, so the multi-connection rules are real rather than skipped |
| `REOPEN` | supported | a second binding taken off the same `state`, so an acknowledged write is observed surviving one |
| `MID_BATCH_FAULT` | supported | a trigger on the object's own `event` table, so atomicity is checked against a fault inside the store's write path |
| `READ_YOUR_OWN_WRITES` | supported | an append is visible to the next read on any handle, so the read-back rules run without waiting on a frontier |
| `REMOVAL` | supported | events removed outside the port are recorded, so ES-38's and ES-40's rules run |
| `READ_FAULT` | declined | by scope, not by incapacity. This adapter's read does not fetch a page at a time across an await, so there is no fetch between two pages to fail; the injection a paged read would need is the one MID_BATCH_FAULT already uses here, a trigger installed through the object's own SQL, and declaring the capability before that read exists would report a green result about a read nothing had faulted |
| `HELD_ABOVE_FRONTIER` | declined | this fixture has not said whether it can hold a committed row above ES-10's visibility frontier; a store that shows a row from the moment it commits it has no such row to stage, and this is that answer given by default rather than by its author |
| `STOPPED_WRITER` | declined | this fixture has not said whether it can stop a writer between taking its positions and committing; a store whose writers take turns has no such moment to stop one in, a store whose writers overlap leaves ES-10 unchecked by declining, and this is that answer given by default rather than by its author |

**This release passes [`happenstance-testkit`](https://crates.io/crates/happenstance-testkit)
1.0.0-rc.1 and [`happenstance-sync-testkit`](https://crates.io/crates/happenstance-sync-testkit)
1.0.0-rc.1**, in the
families this section names. A newer testkit can hold a rule this release has not met.

**The concurrency family is not invoked, and that is a reason rather than a
silence.** `happenstance_testkit::event_store_concurrency_conformance!` binds
`F::Store: EventStore + Send` and its module is `#[cfg(not(target_arch =
"wasm32"))]`, because it starts contenders on real OS threads. This adapter's
store is `!Send` by construction — it is the reason the bare `EventStore` flavour
exists — and `wasm32-unknown-unknown` has no threads, so a `!Send` adapter cannot
invoke that family and is not expected to. It costs this adapter nothing it could
otherwise have had: a Durable Object is a single-threaded actor, so there is no
second writer for a race to elect a winner between. The event-store family still
runs the single-threaded shapes of the same question — interleaved appends on one
handle electing one winner, and a live read stream that does not block an append.

The model family is behind the testkit's off-by-default `proptest` feature and is
absent on this target by construction, so there is nothing here to opt into.

## Read models: the `projection-store` feature

Turned on with `features = ["projection-store"]`, and off by default. It adds
`projection_store::CloudflareProjectionStore`, which keeps read models in the
object's own SQLite and commits their rows and the projection's checkpoint in one
`storage.transactionSync`. Like the ingest store it is built from the raw state,
`CloudflareProjectionStore::from_object_state(state.as_raw())`, because
`SqlStorage` does not reach the transaction. Call its `migrate` where you call the
event store's.

The batch is a list of steps, run in order when it commits. A step is a statement,
or a closure given the object's SQL (`push_step`), which is how a projection reads
the rows it wrote earlier in the same batch. The batch itself answers no reads, so
the two conformance rules that need them report a `SKIP` (PS-12).

`commit_sync` is the same commit as a plain function. Called beside `append_sync`
inside the object's `transactionSync`, it commits the events, the rows that show
them and the checkpoint together. Its documentation says when that is safe.

The projection conformance family runs under the gate's Node host and in a real
Durable Object under local `workerd`, which also reads a commit back after an
eviction. The deployed run includes the family, and has not been made yet.

## Replication: the `sync` feature

Turned on with `features = ["sync"]` on the dependency line. `sync` is off by
default and is the store's half of replication: it adds
`CloudflareIngestStore`, which implements `happenstance-sync`'s `IngestStore` and
this crate's `EventStore`, and re-exports the port as
`happenstance_cloudflare::happenstance_sync`. The bare flavour only, as the event
store is. Each ingest call runs inside the object's own
`storage.transactionSync`, which `SqlStorage` does not reach, so the ingest store
is built from the object's raw `DurableObjectState` instead:
`CloudflareIngestStore::from_object_state(state.as_raw())`, or
`namespaced_from_object_state` for a namespaced log. Migrate the log through
`CloudflareEventStore` first, as before the first append. The identity an ingest
checks claims against is read from `store_meta` on every call. It turns on
`happenstance-core`'s `serde` feature through `happenstance-sync`. The ingest
family runs on `wasm32` under the gate's Node host and under `workerd`.

`CloudflareIngestStore` also implements `WriteGroupStore` (#420, SY-39): it
reads the log back in the writes that made it, one group per append and per
ingested group with its compensation, each with the guard it arrived under,
which is what a runner pushes and a store peer serves. `migrate` records them
in two columns it adds to the event table where they are missing,
`write_group` and `group_guard`; a row written before them reads as a group of
its own. There is no schema marker, so an older build keeps opening a migrated
object and writes rows that read as groups of one: deploy this build to every
writer and peer of an object before it serves replication. The write-group
family runs where the ingest family does.

`migrate` also creates the **removal record** (#483, #484, SY-40): a table,
`event_removed`, and an `AFTER DELETE` trigger on `event` that records the
origin identity of every event deleted from the log, by this crate or by any
other statement the object runs, such as a retention job's `DELETE`. Ingest
skips an event whose identity is recorded there and counts it in
`Ingested::skipped`, so a pruned object that re-pulls, or is re-pushed, what it
pruned neither takes the events back nor refuses its own as
`UnheldOwnIdentity`. A recorded event is dropped before it is staged, so it
spends no position, and an own claim the object never held is still refused
(SY-38). The probe runs only once the record holds a row. A namespaced log
keeps its own, `{namespace}_event_removed`. Like the write-group columns it is
created `IF NOT EXISTS`, with no schema marker, and an older build ignores it,
re-admitting what it ingests: deploy this build to every writer of an object
before it serves replication again. Rows deleted before this build migrated the
object are not recorded; to record one by hand, run `INSERT INTO event_removed
(origin_store, origin_position) VALUES (X'<origin store id, 16 bytes>',
<origin position>)`. The record grows by one small row per removed event and is
kept for ever: deleting a row of it lets that identity be ingested again, so do
that only once no peer can offer the event.

### The object as a sync peer over HTTP

`happenstance_cloudflare::sync_http` (#130) is the object's side of a network
peer: `serve_sync_request` answers a `POST` on `/sync/pull` or `/sync/push`
by handing its body to `happenstance-sync`'s `serve_sync_adjudicated` over a
`CloudflareSyncPeer`, a `StoreSyncPeer` whose two halves are the object's
`CloudflareIngestStore`. Mount it in the object's `fetch`:

```rust,ignore
use happenstance_cloudflare::happenstance_sync::StoreSyncPeer;
use happenstance_cloudflare::sync_http::{serve_sync_request, sync_route};

// Inside `fetch`, after `migrate`, with `store` built by `from_object_state`.
if let Some(route) = sync_route(&request.path()) {
    let peer = StoreSyncPeer::new(store.clone(), store);
    return serve_sync_request(&peer, route, request).await;
}
```

An object that adjudicates what its devices push gives the peer its merge rule with
`with_adjudicator(rule)`, and serves it through the same call.

A client is any HTTP library behind an `Exchange`, under a `RemoteSyncPeer`,
sending postcard envelopes as `POST` bodies. The wire carries no error
message, so a refusal travels as a status, and `status_for` and `class_for` are
the one table both ends read: `Transient` 503, `Split` 413, `Park` 422, `Stop`
400, with any other 5xx, 408 and 429 read back as `Transient` and every other
status as `Stop`. A body longer than the peer's `max_batch_bytes` plus 5 MiB of
envelope is refused with 413 before it is buffered, and one that would hold more
than `max_batch_parts` once decoded is refused with 413 before it is. The limits are not on the
wire either (ADR-0097): configure both ends alike.

The sync conformance family runs against this handler on the gate's Node host
and under `workerd`, local and deployed, and `harness/workerd` replicates a
native SQLite store through a real object over HTTP in the same CI job. A
Durable Object that is reset answers under a new `StoreId`, which the runner's
incarnation check turns into a stopped edge.

## The limits this store declares

The adapter refuses an oversized batch **before it issues any SQL**, which is what
lets the refusal name which ceiling was crossed and guarantees no row of it
landed.

| Limit | Declared | Refused as |
| --- | --- | --- |
| payload (`data`) | 1,048,576 bytes (1 MiB) | `AppendError::ExceedsStoreLimit { limit: StoreLimit::EventDataLen, .. }` |
| tags per event | 1,024 | `… limit: StoreLimit::TagsPerEvent` |
| events per append | 1,024 | `… limit: StoreLimit::EventsPerBatch` |
| `metadata` per event | 524,288 bytes (512 KiB) | `… limit: StoreLimit::MetadataLen` |
| tags per call, summed over its events | 262,144 | `… limit: StoreLimit::TagsPerBatch` |

Read the first four as **this adapter's stated refusal policy, not a measured
physical wall** — the difference is the whole of what is honest here. No physical wall was
observable on the executing host at eight times the payload figure, sixteen times
the tag figure or eight times the batch figure, and that host is a Node process
rather than `workerd`, so it does not enforce the platform's documented caps at
all. All four are carved from the 2 MB row limit Cloudflare documented when they
were set, less the row's other columns. It now documents 8 MB, and the ceilings
stay. The first three clear the specification's guaranteed minimum widely. The metadata
ceiling has no minimum to clear (ADR-0043), and it is sized so that one row at
all four ceilings is 1,835,264 bytes and still fits ([ADR-0093](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0093-cloudflare-metadata-ceiling-is-carved-from-the-documented-row-limit.md)). What *was* measured, twice
and reproducibly: the declared value is accepted and read back byte-for-byte, and
one more is refused, naming the ceiling it crossed.

The fifth is different: it **is** placed against a wall a deployed object hit. One
call of 757 events of 1,024 tags each ran past a deployed object's CPU limit and
reset it, and one of 1,016 such events, and later one of 512, ran past its
storage-operation timeout. 262,144 tags is 256 such events, half the lowest
wall and 32 times the `MIN_SUPPORTED_TAGS_PER_BATCH` floor of 8,192
([ADR-0100](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0100-cloudflare-declares-a-tags-per-call-ceiling.md)).
An `ingest` call counts every foreign event and every compensation toward it, and a
sync runner reads the refusal as `Split`: the call is too big, and its events are
not.

That wall is not refused, because it is not reached from inside the object: it
resets the object, and the store goes with it. A call that crosses it ends in
one of two throws, which the deployed runs recorded word for word:
`Durable Object storage operation exceeded timeout which caused object to be reset.`
and `Durable Object exceeded its CPU time limit and was reset.` Neither becomes a
`CloudflareEventStoreError`, so this crate's `Classify` never sees one. They
reach only a caller that holds a stub to the object, as a rejected `fetch`, and
such a caller should read either one as `Split`: in every recorded case a
smaller batch landed. Two cautions come with that reading. A batch of one event
cannot be split, and a CPU-limit reset can be caused by another request on the
same object, where retrying is the remedy. Nothing in this workspace acts on the
reading yet; it is how the `workerd` harness labels a reset. A reset on a call at
or under the declared 262,144 tags is not expected at all: it falsifies
ADR-0100, and is worth an issue.

One more limit belongs beside them, because it is the store's and not the
platform's: **positions are bounded by 2^53, not 2^64.** Workers SQL widens an
integer through a JavaScript number on the way out, so a position above
`Number.MAX_SAFE_INTEGER` is not round-trippable even though `NonZeroU64` permits
it. A stored value that crossed the line is reported as
`CloudflareEventStoreError::StoredPosition` rather than silently narrowed.

## After a point-in-time restore

A Durable Object's storage can be rolled back to a bookmark: `getBookmarkForTime`
or `getCurrentBookmark`, then `onNextSessionRestoreBookmark(bookmark)` and a
restart of the object. That rolls back everything this store keeps: its events,
the `store_meta` row that holds its `StoreId`, the counter that hands out
positions and the removal record. Without a re-mint, the restored object hands out positions it already
gave to events written after the bookmark, under the same `StoreId`, and every
replication peer that saw those events drops the new ones as duplicates, with no
error anywhere.

This store mints its `StoreId` once and keeps it. The specification (VT-6) allows
that only because the deployment is documented to re-mint after a restore, and
this is the document:

1. Restore: call `onNextSessionRestoreBookmark(bookmark)` and restart the object
   with `ctx.abort()`. `worker` 0.10 binds neither call, so this step is
   JavaScript, or `js_sys::Reflect` from Rust.
2. Before the restored object accepts its first append, call
   `CloudflareEventStore::remint_identity` on every log in it: the store `new`
   builds, and one per `TableNamespace`.
3. Resume appends.

The object cannot tell that it was restored. The platform sends no signal, and
anything the store could write to remember is rolled back with it. So step 2 has
to be driven from outside the object, by whatever performed the restore, while it
keeps appends away. Events from before the bookmark keep the identity they were
written with. Re-minting when no restore happened breaks nothing; it only starts a
new origin for later events. Every handle reads the identity on each append, so a
handle built before the re-mint stamps the new one.

```rust,no_run
use happenstance_cloudflare::{CloudflareEventStore, CloudflareEventStoreError, SqlStorage};

// Run once, in the first session after the restore, before any append.
fn after_restore(state: &worker::State) -> Result<(), CloudflareEventStoreError> {
    let store = CloudflareEventStore::new(SqlStorage::new(state.storage().sql()));
    let _new_incarnation = store.remint_identity()?;
    Ok(())
}
```

This is tested against a simulated restore in the crate's Node host, and run
against a real bookmark restore on a deployed Durable Object by the `workerd` CI
job: after the restore and the re-mint, no `EventId` is reissued for a different
event, while a control that skips the re-mint reissues one. That run is asserted
when the restore runs and recorded when it cannot, and local `workerd` cannot
make it, because it does not implement a restore.

## Where it runs

`wasm32-unknown-unknown` is the target this crate exists for and the only one
where its bindings resolve to a live JavaScript heap. It also compiles for the
host, which is a convenience for contributors rather than evidence: every
`worker` binding it links there resolves to a stub that panics when called.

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

MIT OR Apache-2.0, at your option. Both texts are in this directory.
