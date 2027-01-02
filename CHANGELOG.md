# Changelog

Notable changes to `happenstance`, `happenstance-core`, `happenstance-testkit`,
`happenstance-sqlite`, `happenstance-cloudflare`, `happenstance-postgres`,
`happenstance-neon`, `happenstance-sync` and `happenstance-sync-testkit` —
every crate this workspace currently publishes.

`cargo xtask lints` derives that set from `xtask/src/package.rs`'s
`PUBLISHABLE` and fails this file if the two disagree, so the scope above
stays exactly as wide as what actually ships.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
the project follows [semantic versioning](https://semver.org/spec/v2.0.0.html)
from `0.1.0` onward.

Started at the beginning rather than reconstructed at release time. A changelog
assembled from twelve phases of `git log` records what the commits said, which is
not the same as what a user needed to be told.

**Two things this project versions unusually, stated once here:**

- **`happenstance-testkit` has its own version**, independent of the other
  crates. Adding a conformance rule is a semver-*minor* change that can turn a
  passing adapter's CI red, so treat a minor bump there as breaking and pin it
  exactly.
- **`ProjectionStore` shipped behind an off-by-default `unstable-projection`
  feature at `0.2.0`** and was exempt from semver. It is not, from `0.3.0`:
  ADR-0063 lifted the gate on the evidence ADR-0062 produced. The feature
  survived on `happenstance-core` as an empty name, so that `0.2.0` manifests
  resolved, until `0.4.0` removed it. `happenstance`'s feature of the same name
  gated the typed **runner** until `0.5.0` removed it too; see `[0.5.0]`
  and [`spec/SPECIFICATION.md`](spec/SPECIFICATION.md) §4.

**What semver covers, from `1.0.0`** (ADR-0066 §5, mirrored in [`SECURITY.md`](SECURITY.md)):
every public item of the nine crates and the behaviour every `[FROZEN]` clause promises, except
`#[doc(hidden)]` items, `Display` and `Debug` text, rustdoc prose, and `happenstance-postgres`'s
naive arm, a `--cfg happenstance_naive_arm` and never API. A new conformance rule for a clause
already frozen is a minor release of its testkit (CF-29, CF-31).

## [Unreleased]

### What this means for you

- If you mount a conformance suite with `attributes = [...]`, it has one more test than before. If
  that test fails, your suite ran no rules until now: add `#[tokio::test]`, or your runtime's test
  attribute, to the list.
- Nothing else changes, and no application code is affected.

### Documentation

- **Stop a view's runner before you reset the view** (#818). A reset in the middle of a run loses the
  rows written before it, and nothing returns an error. This was already so. The guide to rebuilding
  a read model and `ProjectionStore::reset` now say it.

### Changed

- **Nine more clauses of the specification are promises from `1.0.0`** (#628, ADR-0135). A view
  stops when it is run against another store's log (PS-40) or with another query (PS-42), and a
  view over several scopes reads each event once (PS-41). A sync pull never waits behind a write
  too large for a page (SY-41), and a reused event identity is reported (SY-42). The others bind
  people who write adapters: CF-14, CF-17, CF-34 and CF-46. No behaviour changes.

### Fixed

- **`happenstance-testkit` and `happenstance-sync-testkit`: a suite whose rules are not tests now
  fails** (#780). `attributes = [...]` replaces the test attribute, so a list without one, such as
  `attributes = [#[ignore = "needs a server"]]`, ran no rule and passed. Each suite mounted with
  `attributes` now adds a test, `every_rule_is_a_test`, that fails and names the rules. It is not
  ignored with the rest, so your test count goes up by one for each such suite. There is no such
  test on `wasm32`. A suite mounted without `attributes`, or with `emit`, does not change.
- **`happenstance-cloudflare`: the documentation gave Cloudflare's old row limit** (#791). Cloudflare
  raised it from 2 MB to 8 MB. The limits this store declares have not changed.

## [1.0.0-rc.1] — 2027-01-01

### What this means for you

This is the release candidate for `1.0.0`. Try it on a copy of your log and report what breaks.
It adds a backup file for a whole log, read models inside a Durable Object, and sync that uploads
only what the far side lacks. Two things behave differently from `0.9.0`: a projection whose query
changed stops until you start it again, and a push the far side can never take stops only the push.
Two fixes refuse what `0.9.0` let through. Read
[`docs/upgrading-to-1-0.md`](docs/upgrading-to-1-0.md) first. Cargo picks a candidate only if you
name it in full, `1.0.0-rc.1`.

### Added

- **`happenstance-testkit`, `happenstance-sync-testkit`: every conformance suite macro takes
  `attributes = [...]`** (#717) where it takes `emit`. What you list goes on each test, so an adapter
  whose rules need a live server can write `#[tokio::test] #[ignore = "..."]` once instead of copying
  an emitter for each family. Every existing form and emitter is unchanged.
- **`happenstance`: a `tracing` feature** (#606,
  [ADR-0132](.kb/decisions/0132-the-typed-layer-has-an-optional-tracing-feature.md)), off by
  default. With it on, each command is a span that says how many attempts it took, and each chunk
  a projection commits is an event that names the view and the position it has reached, so a long
  rebuild can be told from a hang. No field holds a payload, a tag, metadata or an error's text.
  Off, the build links nothing new.
- **`happenstance`: `projection_query`** (#673) returns the query a projection's runs read with. Use
  it to ask whether a view has missed an event, before you commit its row beside your own append,
  or how far behind it is. A query written by hand can leave out an event type or a scope, and the
  missed event then looks like nothing missed.
- **`CloudflareProjectionStore`** in `happenstance-cloudflare`, behind the new `projection-store`
  feature (#453): read models in the object's own SQLite, their rows and the checkpoint in one
  `transactionSync`. A batch takes statements, and closures that run inside the commit and can
  read what the batch has written (`CloudflareBatch::push_step`). `commit_sync` runs inside your
  own transaction beside `append_sync`, so events, their rows and the checkpoint commit
  together. It passes the projection suite under local `workerd`; the two rules for a batch
  that answers reads are skipped, as they are for the other buffered stores.
- **`CloudflareEventStore::is_violated_sync`** in `happenstance-cloudflare` (#453): whether an
  event in the log violates a condition, as a plain `fn`. Inside your own transaction it says
  whether a projection has missed anything it wants, before you commit past it.
- **A log exported to a file, and restored from it** (#557), in `happenstance-sync` behind the new
  `backup` feature. `Export` writes the whole log, or only what came after an earlier file, as
  chunks you put wherever you keep files. `BackupCheck` and `Chain` refuse a file that is cut short
  or changed, and a list with a gap or an overlap, before anything is written. `Restore` writes the
  files into a new store with every identity, time, write group and guard kept, and
  `Restore::comparing` checks a store against them. It works over every store that implements the
  sync ports; a write over the target's own limits is refused, so restore into the same kind of
  store. The file format is version 1, written down in the module's documentation, and later
  versions of the crate keep reading it. `docs/run-on-a-durable-object.md` has the routine. The
  feature adds one dependency, `sha2`.
- **`happenstance-sync-testkit`: a write-group rule for writers that interleave** (#455, SY-39).
  `interleaved_appends_read_back_whole_in_first_order` reads two appends whose positions alternate,
  and rejects a store that reads in position order and cuts both. It is skipped unless your
  `IngestFixture` declares the new `INTERLEAVED_APPENDS` capability and implements
  `append_interleaved`. Do that if your store lets two writers overlap; the Postgres and Neon
  stores do, and pass.
- **`happenstance-sync`: `Edge::with_resume_token`** (#602), so `Edge::restored(watermark)` can go on
  reading where the last run stopped. Without the token a restored edge reads the far side's log
  from the start, which a Durable Object did after every eviction. The application stores the
  token; [Sync a device](docs/sync-a-device.md) shows how. If such an edge meets a local group over
  the peer's limits that it does not recognise, it reads from the start once before it offers it.
- **`happenstance-testkit`: a refused append, read or head names the line that made the call** (#718).
  The failure message ends with `(called at ...)`, so you can see which step your store refused. A few
  rules make the call in a helper they share, and then it is the helper's line.
- **`happenstance-testkit`: a failing rule names the clauses it checks** (#719), as in
  `FAIL append_is_atomic checks ES-18 in spec/SPECIFICATION.md`. Every shipped emitter and the
  `attributes` form print it, except `attributes` on `wasm32`, where a panic ends the program first.
  An emitter of your own prints it once you copy the `NamesClauses` line from a shipped one.

### Changed

- **`happenstance-postgres` and `happenstance-neon`: a sync watermark no longer reads every event**
  (#702). Each sync asks the store for the highest position it holds from each origin. The query
  read the whole origin index, and now seeks once for each origin. On a log of a million events
  from five origins it went from 6,050 pages and 82 ms to 20 pages and 0.1 ms on PostgreSQL 16. It
  costs more when each origin holds only a few events. On a log of 200,000 the two break even
  between 16 and 32 events an origin, and at one event each it goes from under 100 ms to
  700-850 ms. `0.9.0` made the same change on SQLite and the Durable Object.
- **`happenstance-sync`: a push is counted before it is decoded** (#707). `serve_sync` bounded a
  push by its bytes alone, and some shapes take far more memory than bytes: 5 MB of one-byte tags
  took 84 MB, and 5 MB of guard conditions 143 MB, when a Durable Object has 128 MB. Only a body
  built by hand did that. A push of more than 4,096 tags, guard parts, groups and events for each
  event the peer accepts, 524,288 under `PeerLimits::minimum`, is now refused as `Split` with the
  new `StorePeerError::TooManyParts`. `PeerLimits::max_batch_parts` is the limit. Under local
  `workerd`, no shape measured at `happenstance-cloudflare`'s request cap now takes more than
  45 MB. A push of too many events is refused before it is decoded too, so one that also
  holds an event too large for the peer is now `Split` first, where it was `Park`. Nothing a store
  with a tag ceiling sends is refused; the in-memory store is the only one here without.
- **`happenstance-sync`: a push the far side can never take no longer stops the pull** (#454).
  **Breaking (behaviour).** The edge moves to the new `EdgeState::PushParked`, sends nothing more,
  and goes on receiving what everyone else wrote. It used to move to `EdgeState::Parked` and do
  nothing at all. The step that meets the refusal still returns it; a run first pulls what is
  there, then offers the write again and returns the answer. A refused push of several writes
  is halved first, as a split is, so the good writes ahead of the bad one land: **a step can return
  several refusals of class `Park` while the edge is still `Running`**, so read the state and not
  the class. **After that, a step returns `Ok` with `pushed` at 0, where it returned
  `StepError::Parked`**, so an alarm on a stuck push has to read the state, and a loop that waits
  for `is_synced()` has to end on it too. A pulled event the local store can never hold still parks
  the whole edge. While the push is parked, `SyncStatus::pending` is a lower bound.
- **A projection whose query changed stops instead of replaying** (#597, PS-42,
  [ADR-0131](.kb/decisions/0131-a-changed-query-stops-the-run.md)). **Breaking (behaviour).**
  A run records its query under a new id, `query_checkpoint_id`. A later run of the same name
  with an event type added, or a scope changed, returns the new `ProjectionError::QueryChanged`
  and applies nothing. It used to replay the log onto the rows the old query had built, so counts
  doubled and a dropped scope's rows stayed. **To go ahead with a changed query**, stop every
  runner of the old one, reset
  `checkpoint_id`, then reset `query_checkpoint_id` with the view's deletes in the same batch; the
  page of `query_checkpoint_id` has the program. **Two projections that share a name and differ in
  scope or event types now need two names.** Stop the renamed one's runners and carry its place
  across, as that page shows: a new name starts from the first event, and would count its old rows
  again. A view built by an earlier release adopts the query
  of its first run, so do not change a query in the deploy that brings this in. Every run reads
  one more checkpoint, and a view's first run makes one more empty commit, whose failure is the
  new `ProjectionError::RecordQuery`.
- **`happenstance-sync`: an edge no longer pushes back what it has just pulled** (#603, SY-27,
  [ADR-0130](.kb/decisions/0130-an-edge-passes-over-what-its-peer-sent.md)). With five devices on
  one hub, four fifths of what they pushed had come from the hub, and a new device uploaded the
  whole log it had just downloaded. `runner::Edge` now passes over a write group whose every event
  the far side sent it, and moves its watermark past it. An event the far side did not send is
  still offered, whichever store wrote it. `Stepped::pushed` and `SyncStatus::pending` count fewer
  events as a result. `Edge::run` on an edge resumed from a token may read on past up to 1,024
  pages it already holds, where the far side cannot say how much is waiting. No message changes, so
  either side can be upgraded first.

### Fixed

- **A projection batch cannot end the transaction it runs in** (#730), in `happenstance-sqlite`,
  `happenstance-postgres` and `happenstance-neon`. A `COMMIT` in a batch stored the rows before it
  outside the checkpoint's transaction, and a `ROLLBACK` dropped them and still moved the
  checkpoint past their events. On Postgres the commit then reported success. A statement that
  would do either now fails the commit or the reset with the new `EndsTransaction` error, and
  neither the rows nor the checkpoint move. Savepoints, and a rollback to one, still work. The
  Durable Object store already refused both, because its runtime does.

### `1.0.0-rc.1` trace

Every break since `0.9.0`, each with the decision that caused it. **Run:** `cargo semver-checks
--baseline-version 0.9.0 --release-type minor` (0.52.0) over the nine crates on 2027-01-01. No lint
fires in any of them, so every row is a hand row: a change in behaviour, which no lint sees. Run
against `0.4.6`, the baseline phase 21 named, it finds only breaks that the `0.5.0` and `0.9.0`
traces already carry.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| H1 | `happenstance` | a run whose query differs from its view's last one returns `ProjectionError::QueryChanged` and applies nothing, where it replayed the log; two projections of one name with different queries need two names; every run reads one more checkpoint (behaviour) | hand | PS-42, [ADR-0131](.kb/decisions/0131-a-changed-query-stops-the-run.md) (#597) | Changed |
| H2 | `happenstance-sync` | a push the far side can never take moves the edge to `EdgeState::PushParked` and later steps return `Ok`, where it moved to `Parked` and they returned `StepError::Parked`; a step can return a `Park` refusal while the edge is `Running` (behaviour) | hand | the owner, 2026-12-31 (#454) | Changed |
| H3 | `happenstance-sync` | a push of more parts than `PeerLimits::max_batch_parts` is refused as `StorePeerError::TooManyParts`, where it was decoded; one with too many events and an oversized event is `Split` first, where it was `Park` (behaviour) | hand | #707 | Changed |
| H4 | `happenstance-sqlite`, `happenstance-postgres`, `happenstance-neon` | a projection batch holding a statement that ends its transaction fails with `EndsTransaction`, where it ran (behaviour) | hand | #730 | Fixed |

**Not breaks, recorded so the absence is a decision:** an edge offers fewer events than before,
because it passes over what its peer sent ([ADR-0130](.kb/decisions/0130-an-edge-passes-over-what-its-peer-sent.md),
#603), so a test that asserts an exact `Stepped::pushed` may change. The write-group rule of #455
is skipped unless a fixture declares the new capability, so no passing adapter turns red. Every new
error variant is on a `#[non_exhaustive]` enum. No schema version and no message format moved.

## [0.9.0] — 2026-12-31

### What this means for you

Upgrade if you use Postgres or Neon, sync SQLite stores, restore a `MemoryEventStore`, or keep
a running total in a projection: `0.8.0` can lose, skip or miscount events in each case. A
Durable Object store also bills for far fewer rows on a long log.

**On Postgres or Neon, this upgrade needs a stop**: stop every `0.8` process, migrate, then
deploy. A `0.9` store refuses a database that has not been migrated, and a `0.8` process cannot
write to one that has. On Cloudflare Workers, your own `worker` dependency has to move to `0.10`
in the same change. An application on SQLite that does not sync has little to change: beyond the
restore and running-total cases above, look at it if it marks a checkpoint `Rebuilding` itself,
and expect a unit test to fail where its decision is one `commit` would refuse.

**Breaking from `0.8.x`**, and the last breaking release before `1.0.0-rc.1`: read
[`docs/upgrading-to-0-9.md`](docs/upgrading-to-0-9.md) before upgrading. Each break is labelled
in place and traced at the end of this section.

### Added

- **`CloudflareEventStore::append_sync`** in `happenstance-cloudflare` (#555): the append as a
  plain `fn`, to call inside your own `transactionSync` so that events and rows of your own
  commit together. The condition is checked inside the transaction, and an error later in the
  callback removes the events and leaves the store usable. The position it returns is final only
  once the transaction commits. `EventStore::append` now calls it, with no change in behaviour.
- **`happenstance-postgres` has a walkthrough that compiles and runs** (#594). The crate root
  shows a pool, the migrations, `commit` and `run_projection` as one compiled block, the README's
  snippet is compiled too, and `examples/walkthrough.rs` is the whole program, run in CI against a
  live server.
- **`IngestGroup::kept_guard`** in `happenstance-sync`: the guard a store keeps with a group.
- **`happenstance`: metadata of your own through the typed layer** (#561). `commit_with_metadata`
  is `commit_with` plus the bytes to store beside every event the decision produces: who acted,
  what caused it. A projection reads them from `Delivered::metadata`, and a decision model by
  overriding the new `DecisionModel::apply_delivered`, whose default calls `apply` as before.
  `testing`'s `event_with_metadata` seeds one for a test of such a model.
  Events written before this read back unchanged, with no metadata, and an event written without
  this crate hands back all of its own. The library reads none of the bytes. The stored format is
  the one `commit` has always written.
- **`happenstance`: `encode_event`** builds the `Event` a command would have appended, codec tag
  included (#492). A merge rule's compensation built with it decodes under a reader that passes
  another codec, if its build carries the one that wrote it; one built by hand does not.
  `examples/two-devices-one-seat` now uses it.
- **`happenstance-sync-testkit`: SY-6's and ES-29's rule, `wire_condition_with_after_is_refused`**,
  in the write-group family (#536). It ingests a group whose guard carries an `after` that
  would reject in the receiver's numbering, and requires the event to land, nothing to be
  compensated and the group to read back with no guard. It fails a store that evaluates the
  foreign `after` and drops the fact, and one that keeps the position-relative guard, as every
  store did before. A new rule is a minor for this crate; pin it exactly.
- **`happenstance-sync-testkit`: a rule for two stores in different orders** (#535, SY-19).
  **It can turn a passing store red.** `two_peers_disagree_on_total_order` gives two stores the
  same foreign events in opposite orders, and holds each to its own arrival order: a condition
  read before the second arrival is refused, and one read to the head is accepted. It fails a
  store that compares `after` with the position an ingested event's origin gave it.
- **`happenstance-sync-testkit`: a rule for payloads no codec reads** (#535, SY-35, ADR-0128).
  **It can turn a passing peer red.** `undecodable_bytes_survive_the_peer` pushes data and
  metadata that are not UTF-8 and requires them back byte for byte. It fails a peer that keeps
  payloads as text, which every earlier rule passed because their payloads are readable.
- **`happenstance-postgres` and `happenstance-neon`: `SchemaNeedsMigration` and
  `UnsupportedSchemaVersion`** on `PostgresEventStoreError` and `NeonError` (#579), named as
  `happenstance-sqlite`'s are. `PostgresEventStoreError::ForeignEventTable` too, and
  `migration::MIGRATION_5` in `happenstance-postgres`. `happenstance-neon` gains
  `migration::SCHEMA_VERSION` and `migration::event_log_request`, one request that carries
  every event-log migration.
- **`happenstance-testkit` and `happenstance-sync-testkit`: three rules that race a guarded
  append with a writer of another kind** (#588, ES-25).
  `a_guard_holds_against_a_concurrent_unconditional_append` and
  `a_guard_holds_against_a_one_way_overlap` are in the concurrency family, and
  `a_guard_holds_against_a_concurrent_ingest` is in the ingest family. They fail a store whose
  condition holds only against other conditional appends, as `happenstance-postgres` and
  `happenstance-neon` did (#571). A suite that passed under `0.8` can fail. A new rule is a
  minor for these crates; pin them exactly.
- **`happenstance-testkit`: a rule for a late event on a store that runs its writes elsewhere**
  (#589, ES-10). `a_stopped_writer_never_lands_beneath_an_observed_position` holds one append
  between its positions and its commit, commits a second, and fails a store whose reads then show
  an event beneath one already seen. The suite's older rule stops a writer by not polling it, so
  `happenstance-postgres` and `happenstance-neon` passed it with that defect (#570). The new rule
  needs the fixture's help: `Fixture::STOPPED_WRITER`, `arm_stopped_writer`,
  `until_a_writer_stops` and `release_stopped_writer`, all with provided bodies, and
  `UNSTATED_STOPPED_WRITER`. A fixture that says nothing declines and the rule reports a skip. If
  your store's writers overlap, support it.
- **`happenstance-sync-testkit`: SY-16's rule, `resume_survives_a_dropped_peer_handle`**, in the
  sync peer family (#535). It drops the handle that issued a resume token, connects a new one
  and resumes from the token, and fails a peer that keeps a reader's place in the handle rather
  than in the token, which hands a reconnecting runner the whole log again. A new rule is a
  minor for this crate; pin it exactly.
- **`happenstance-testkit`: a rule for large checkpoint positions** (#672). **It can turn a
  passing projection adapter red.** `a_large_position_is_kept_exactly` commits a checkpoint
  at `i64::MAX - 1` and at `i64::MAX` and reads each back. The typed runner's first commit
  records which log it reads as a position anywhere in that range (PS-40), so a store that
  rounds or refuses one passed all nineteen rules and could not be used with
  `run_projection`. **To upgrade:** store the position as a 64-bit integer, or as text where
  the platform's only number is a double.
- **The guide says how to let a device hold only part of a log** (#716): an access boundary or a
  recent window, each a store of its own that the hub feeds. A tested program on SQLite is beside
  it, `cargo run -p two-devices-one-seat --example part-of-a-log`.
- **The guide has a page on running happenstance in production, and one on what it leaves to
  you** (#609). The first covers the projection loop, deploying a schema, retries, what to watch,
  encodings and backups. The second covers snapshots, erasure, encryption, outboxes, tenants and
  subscriptions.
- **`happenstance-sync-testkit`: SY-41's rule, `a_pull_never_stalls_behind_an_oversized_group`**,
  in the sync peer family (#565, ADR-0123). It puts a write group over the peer's declared limits
  on the far side, between two small ones, and fails a peer that answers its pulls with nothing
  from then on, steps over the group, splits it, sends another beside it, or refuses it as
  `Transient`. No push can place that group, so `SyncFixture` gains `OVERSIZED_GROUP` and
  `land_oversized`, with `Landed`, and `land_in_store` as the body for a peer over an
  `IngestStore`. **A peer fixture that says nothing about `OVERSIZED_GROUP` fails
  `every_declined_capability_is_stated_by_this_fixture`**: support it, or decline it in your own
  words. A new rule is a minor for this crate; pin it exactly.
- **A reused event identity is reported** (#572, SY-42,
  [ADR-0124](.kb/decisions/0124-a-reused-identity-is-reported-not-refused.md)). A store that
  goes back past events it has synced, as a restored backup does, and then appends gives two
  events one identity. Each side skipped the other's as a re-delivery, and the edge reported
  itself synced over two different logs. `Ingested::diverged` now names every event a call
  skipped whose type, payload, metadata, tags or recorded time differ from the event held, on
  `MemoryIngestStore` and all four adapters, and `runner::SyncStatus::diverged` collects them
  over an edge's pulls. The event is still skipped, the call still succeeds and `is_synced` does
  not change, so nothing that synced before stops. Each skipped event costs one more indexed
  read. `docs/sync-a-device.md` says what to do with one.
- **`happenstance-sync-testkit`: SY-42's rule, `a_reused_identity_is_skipped_and_reported`**, in
  the ingest family (#572). It fails a store that skips such an event in silence, which every
  store did, one that refuses the call, one that reports a true re-delivery, and one that misses
  a clash inside a single call. SY-40's rule, `a_removed_event_is_not_readmitted`, now also fails
  a store that reports a removed identity. A new rule is a minor for this crate; pin it exactly.
- **`happenstance-testkit`: CF-46's rule, `a_fixture_that_trails_its_own_appends_can_settle`**
  (#580, ADR-0126). It fails a fixture that declines `READ_YOUR_OWN_WRITES` and whose
  `settle_frontier` answers `Settled::Nothing`. Before, every rule that reads back its own append
  skipped against such a fixture and the run was green. If it fails for you, override
  `settle_frontier` to wait until a read shows every row your store holds, and answer
  `Settled::Visible`. A new rule is a minor for this crate; pin it exactly.

### Changed

- **`happenstance-postgres` and `happenstance-neon` record the schema version in the database
  and refuse any other** (#579). **Breaking (behaviour).** Migration 5 writes `schema_version`,
  now 4, beside the store's identity. A store finds an older schema, or one from `0.8`, which
  recorded none, and fails with `SchemaNeedsMigration`; it finds a newer one and fails with
  `UnsupportedSchemaVersion`. Before, a build ran against any schema until a statement met a
  column it did not know. The check costs an append no round trip. **`0.8` writers fail against
  a migrated database**, with a not-null violation and nothing written, because the migration
  takes away the default on `event.xact_id`. `0.8` readers still run. **Stop every `0.8`
  process, migrate, then deploy**: [`docs/upgrading-to-0-9.md`](docs/upgrading-to-0-9.md) has
  the steps and the one statement that undoes it. `migration::apply` also refuses a schema a
  newer build migrated, and one holding an unrelated relation called `event`.
- **ES-18 promises a store unchanged *as observed through the port***, not a byte-identical one
  (ADR-0118). A rejected append still leaves nothing a read, `head` or an append condition can
  see. Positions it consumed are excepted and may show as gaps, as they already did on Postgres,
  Neon and the Durable Object. No store changes behaviour; `EventStore::append`'s documentation
  and two conformance rules' messages now say this.
- **`happenstance-cloudflare`: `serve_sync_request` serves a peer with its own merge rule**
  (#577). It took a `CloudflareSyncPeer`, whose rule was fixed to `Accept`, so an object that
  sets one with `StoreSyncPeer::with_adjudicator` could not be served through it. The function
  is now generic over the rule and `CloudflareSyncPeer` takes it as a parameter, defaulting to
  `Accept`. Code that calls either needs no change.
- **`happenstance-cloudflare`: the `send_shape` module is hidden** (#578). **Breaking**, in what
  is promised. It holds this crate's own compile checks and was in the documentation by
  accident. It joins `host`, the test double for a Durable Object, which was hidden already:
  `#[doc(hidden)]` items are outside the semver promise (ADR-0066 §5), so either can go in a
  minor release. Both still compile from outside the crate.
- **`happenstance-sqlite` syncs every commit when its `sync` feature is on** (#572, ADR-0122).
  **Breaking (behaviour).** `connection::SYNCHRONOUS` is `2` (`FULL`) in such a build, was `1`
  (`NORMAL`), and `fullfsync` is on, which only Apple platforms act on. Under `NORMAL` a power
  cut could take back an event a peer already held. The next append reused its identity, and the
  peer dropped the new event as a duplicate while the edge reported itself synced. An append now
  costs about one disk sync more: 30 to 199 µs at the median on the host in
  `experiments/synced-tail-power-cut`, and more on a slower disk. Without `sync` nothing changes.
  `new` and `open_on` still set no pragma, so a syncing store built on your own connection needs
  `synchronous = FULL` from you. A device that already lost events this way is not repaired.
- **`happenstance`: a decision no longer holds its whole boundary in memory** (#599).
  `commit` and `commit_with` fold each event as the store yields it, where they used to
  collect every matching event first, and they derive the boundary's query once a read
  rather than once an event. A decision over 20,000 events on SQLite now peaks at about
  0.3 MB rather than 11 MB, with a third fewer heap operations. It takes about as long as
  before. A payload that cannot be decoded is now reported as soon as it is reached, so
  `CommandError::Decode` can be returned where a later read failure used to hide it.
  A model's `scope` is asked when the read begins and not again while it folds, so it must not
  change in `apply`; `happenstance::testing` folds the same way.
- **Every `IngestStore` refuses a guard carrying `after` by not keeping it** (ES-29, SY-6,
  ADR-0114 branch (i), #536). **Breaking (behaviour).** `IngestGroup::kept_guard` is the
  group's guard when every clause is position-free, and `None` when any clause carries an
  `after`; `MemoryIngestStore`, `happenstance-sqlite`, `happenstance-postgres`,
  `happenstance-neon` and `happenstance-cloudflare` record what it returns. The events still
  land and nothing is compensated (SY-1), but `WriteGroupStore::read_groups` hands the group
  back with no guard, so a relay forwards none. An `after` names a position in the origin's
  numbering and means nothing in the receiver's. Local appends were already recorded with no
  guard, so only a foreign or wrong peer could have sent one.
- **`Ingested` and `runner::Stepped` are no longer `Copy`** (#572). **Breaking (signature).**
  `Ingested` carries a set of identities. Borrow it, or `clone()` it where you used it twice.
- **`happenstance-sync` states the range of format versions it reads** (#574, ADR-0125, WF-13).
  **Breaking.** `wire::OLDEST_FORMAT_VERSION` is new, and `WireError::UnsupportedFormatVersion`
  carries `oldest` and `newest` where it carried `supported`. A message from a peer on a newer
  version is class `Park`, was `Stop`, so an HTTP transport answers it 422 rather than 400: the
  edge parks until this side is upgraded. An older version than the range is still `Stop`. The
  range is version 3 alone, so a 0.6 to 0.9 peer is read as before. `WireError` implements
  `Classify`.
- **`MemoryEventStore::restore` returns `Result<Self, InvalidSnapshot>`** (#573). **Breaking.**
  It refuses a snapshot whose positions do not strictly increase, which it used to accept in
  silence. Gaps are still accepted. Add a `?`, or an `expect` where the snapshot is a store's
  own. `InvalidSnapshot` is new in `happenstance-core` and re-exported by `happenstance`, both
  behind `memory`.
- **`happenstance-cloudflare`: an append writes its rows in a few statements**, not one for each
  event and one for each tag (#563). 1,024 events with two tags each took 3,074 statements and
  take 47, and 25 such appends take about 410 ms under a local `workerd` where they took about
  1,000 ms. The largest batch of tags, 256 events of 1,024, takes about 0.9 s where it took
  2.9 s. An append bills for fewer rows written (8,192 before, 7,212 after) and for more rows
  read (5,121 before, 8,237 after), because SQLite unpacks the tags from one parameter. The rows
  stored, the positions and the schema are unchanged. Ingest writes its tags the same way.
- **The Durable Object guide says what an event takes on disk** (#564): about 350 to 470 bytes for
  113 bytes of data and two tags. `experiments/durable-object-footprint` splits it by table and
  records why the schema keeps each of its repetitions.
- **`happenstance-testkit`: a declined capability's `SKIP` line reaches a plain `cargo test`**
  (ADR-0113, #530). `RuleOutcome::report` writes it through a locked `stderr` handle, which
  libtest's capture does not intercept, instead of `println!`, which libtest discarded for a
  passing test unless `--show-output` was passed. `RuleOutcome::report_to` is the new seam it
  writes through. A CI step that greps a run's stdout for `SKIP` lines must now redirect stderr
  (`2>&1`) as well; this repository's `live-postgres` and `live-neon` jobs do.
- **Each adapter README lists what its conformance fixtures decline**, with each fixture's
  stated reason. `happenstance-cloudflare`'s said its fixture declined nothing; it declines
  `READ_FAULT` and `HELD_ABOVE_FRONTIER`, and its publish-readiness test now checks every
  capability `Fixture` declares rather than three.
- **`happenstance-sqlite`, `happenstance-cloudflare`: a sync watermark no longer reads every event**
  (#666). It took the highest position of each origin by walking the whole origin index, each time
  a sync asked; on a Durable Object every row walked is billed. It now takes two seeks an origin,
  however long the log is: for one origin under `workerd`, 4,000 rows of a 4,000-event log before and
  6 after. The answer is unchanged.
- **`happenstance-cloudflare`: a read bills for the page it returns, not for everything the
  query matches** (#553). Each page used to produce the whole matched set again before keeping
  128 rows of it, so a full read cost the square of its result. The page's bounds are now inside
  each arm of the query. Rows read under `workerd` for a full read of a 20,000-event log: every
  event, 3,174,977 before and 20,001 after; every event of one tag, 6,315,134 before and 80,002
  after. A query of several items, one of which matches rarely, is read a stretch of the log at a
  time, so that item does not search to the end of the log for every page; such a page can take
  more statements than `planned_statement_count`. A query for a handful of rare events can bill slightly more than it did (63 rows before
  and 122 after, for 20 events). Results, order and errors are unchanged, and so is the schema.
- **`happenstance-sqlite`: a query of several items no longer costs the square of its result**
  (#647). Beside an item that fills every page, an item naming a tag with a type, several tags, or
  several types could search or sort the rest of the log again for each page. After its first page,
  such a read now looks a stretch of the log at a time, and a read with a limit does so from its
  first page. SQLite ran a third to a half of the instructions for a full read of a 32,000-event
  log, and the gap grows with the log. Results, order and schema are unchanged.
- **`happenstance-sqlite`: starting a read no longer scans the log** (#647). A read samples the
  lowest and highest position before anything else, and one statement asked for both, which SQLite
  answers by walking every event. Each is now one seek. Every read paid this once, whatever its
  query or limit, so many short reads of a long log gain the most.
- **`happenstance-cloudflare`: an append guard with an `after` bills for what landed since it**
  (#554), not for every event the guard's query ever matched: 690,002 rows before and 32 after,
  for a guard ten events behind the head of a 230,000-event log. A guard with no `after` has the
  whole history to consider and costs what it did.
- **`run_projection` and `run_fan_out` refuse a checkpoint that says `Rebuilding`** (PS-24, #596).
  **Breaking (behaviour).** They return the new `ProjectionError::Rebuilding`, which names the
  checkpoint and how far the rebuild got, and write nothing. Before, they resumed it and committed
  `Authority::Live`, so a half-built view was marked ready to serve after one chunk. Neither runner
  writes `Rebuilding`, so this reaches only an application that commits it through
  `ProjectionStore` itself. When your rebuild is finished, commit an empty batch at the same
  position with `Authority::Live`, and the next run resumes after it.
- **`happenstance-postgres`, `happenstance-neon`: an append condition no longer reads the whole
  log** (#604). A condition on a tag that no event carries made Postgres walk back over every
  event, and that is what most conditions look like when the append is allowed: 274 ms before and
  0.4 ms after, on 1,000,000 events. The condition now looks through the newest 1,024 events and
  then asks an index. One that was already fast costs about 0.25 ms more. One kind can be much
  slower: a tag or type that very many events carry, but none of the newest 1,024. The
  append it refuses took 0.5 ms and takes 233 ms when that is 998,000 events, and 3 ms with an
  `after` 10,000 events from the end. The answer and the schema are unchanged.
- **`happenstance-postgres` and `happenstance-neon`: the front pages no longer print test and rule
  counts** (#595), which had gone stale. A gate step now refuses an unchecked count on a published
  page, and a dependency line that names another version than the workspace's.
- **`happenstance`: a unit test refuses what `commit` refuses** (#590). **Breaking (behaviour),
  for tests only.** `testing::given(..).when(..)` now runs `commit`'s own check and JSON
  encoding over what the decision returned. An event outside the decision's boundary is
  `CommandError::OutsideBoundary`, and one that cannot be encoded is `CommandError::Encode`.
  Both used to pass the test and fail the first real command. **To upgrade:** a test this turns
  red has found a decision that `commit` would refuse; the usual cause is an event whose `tags`
  leave out one its model is scoped by.
- **`happenstance-postgres`, `happenstance-neon`: a read is a series of pages** (#601), of up to
  1,024 events and 8 MiB each, which is half of `max_response_bytes` on Neon if that is lower.
  On Postgres a read held one transaction open from its first event to its last, which kept
  vacuum from cleaning up anywhere in the database for as long as the caller took, and held a
  connection. It now holds neither between pages. On Neon a read whose answer passed 64 MiB
  failed as `NeonError::ResponseTooLarge` unless the caller set a limit and paged by hand. It is now
  read to its end, and only one event too large for a response still fails. A read still answers the log as its first
  page found it. **What changes for you:** a long read is a round trip per page, and a whole
  replay costs the server two to four times the work, 1.9 s against 0.45 s for 1,000,000 events.
  Rows deleted from `event` by hand while a read runs can now be missing from its later pages.

### Fixed

- **`happenstance-cloudflare`: a write of heavily tagged events no longer stops a device's sync**
  (#591). `serve_sync_request` allowed 1 MiB beside a batch's payload, so a write of 128 events
  at `happenstance-sqlite`'s 128 tags was refused as too large, could not be halved, and stopped
  the edge. `ENVELOPE_ALLOWANCE` is now 5 MiB, which every write of 128 events on that store
  fits. A larger one is refused as before. It is not more because a body made of very short tags
  takes about 16 times its size in memory, and an isolate has 128 MB. In
  `happenstance-sync`, a write group with no events is now dropped as a batch is read: no store
  sends one, and millions fit in a small body. An `Exchange`
  that caps replies at `max_request_bytes` now accepts larger ones too.
- **`happenstance-neon`: a log of large events no longer stops every pull** (#665). A pull asks for
  129 events by default and was bounded by nothing else, so over events of 1 MiB the answer was
  185 MB, past the 64 MiB response ceiling: the pull failed as `NeonError::ResponseTooLarge`,
  and so did every retry. The statement now ends a page at 8 MiB of payload, metadata, tags and
  guards, counting 512 bytes more for each row, or at half of a lower `max_response_bytes`, and
  says more is waiting: 10 MB for the same pull, and the rest on the next ones. Only one write too large for a response of its own
  still fails. `happenstance-postgres` and `happenstance-sqlite` end a page of write groups at
  8 MiB too, where they held every event a caller asked for. No signature changed.
- **One append over a peer's declared limits no longer stops every later pull** (#565, SY-41,
  [ADR-0123](.kb/decisions/0123-an-oversized-group-is-sent-alone.md)). With the default limits,
  an append of more than 128 events, or of more than 65,536 bytes, on the far side left a device
  receiving nothing from then on, with every pull `Ok` and no failure recorded. `MemorySyncPeer`,
  `StoreSyncPeer` (so the Durable Object's and Postgres's peers too) and `happenstance-neon`'s
  `NeonSyncPeer` now send that write group whole, in a batch of its own. **A pulled batch can
  therefore exceed the limits the peer declares, by one write**: size an `Exchange`'s reply cap
  for the largest append the far store takes. The wire and every signature are unchanged. The fix
  is on the serving side, so upgrade the hub.
- **An edge rebuilt from a watermark and no resume token reads past its first page** (#636).
  Over a far side that answers `Waiting::Unknown`, as `StoreSyncPeer` and `NeonSyncPeer` do
  while there is more to read, `Edge::run` took the first page of events it already held for the
  end and returned `Ok`. A caller that rebuilt the edge on every run, as a Durable Object does
  after an eviction, never received anything past that page. The run now reads on until it has
  reached the end once, up to 1,024 such pages. Keep `Edge::resume_token` too, and none of this
  reading is needed.
- **`runner::Edge` no longer parks on an oversized group its peer sent it** (#565). An edge
  offers its peer everything its log holds, and a group over the peer's limits is refused even
  when the peer already has it. The edge now passes the ones it was sent. One written
  locally, or one your merge rule compensated, is still refused and still parks the edge.
- **Two processes no longer share an in-memory store identity** (#598). `MemoryEventStore::new`
  built its `StoreId` from the clock and a counter, so two processes started in one millisecond
  got the same one, and each dropped the other's replicated events as duplicates. It now uses a
  random seed from the operating system. `wasm32-unknown-unknown` has none, so the first store
  of every process there still gets the same identity: `new` on `MemoryEventStore` and
  `MemoryIngestStore` says so, and `with_store_id` is the way round it.
- **`happenstance-postgres`: a read model can no longer permanently miss an event** (#570,
  #586, ADR-0121). A writer used to take its position and its transaction id in either order,
  so a reader could be shown one event while another, still to commit, held a position beneath
  it. The reader's checkpoint then passed the second event for good. Every write now takes its
  transaction id first, and a reader waits for every writer that could hold a lower position.
  A batch's positions are now consecutive. A model that already missed an event stays wrong
  until you rebuild it.
- **`happenstance-postgres`: a concurrent write can no longer get past an append condition**
  (#571, #586, ADR-0121). A condition was enforced by `SERIALIZABLE`, which sees only other
  `SERIALIZABLE` transactions, and an append without a condition, or an ingest, was not one. A
  condition now takes locks that every write takes part in. It is judged once, after the lock,
  so the store no longer retries, and `AppendError::Busy` now means your `lock_timeout` ran
  out. An `INSERT` into `event` of your own must go through migration 5's functions. A batch
  with more different tags and types than half of `max_locks_per_transaction` waits for every
  other writer.
- **`happenstance-neon`: the same two defects are fixed** (#570, #571, #587, ADR-0121), in the
  same way. An append is now one statement in one round trip, with a condition or without, and
  no longer retried. `NeonEventStore::SERIALISATION_ATTEMPTS` and `NeonConfig::with_isolation`
  are deprecated, and nothing reads `NeonConfig::isolation`: a condition no longer depends on
  it, where setting it to anything but `Serializable` used to switch conditions off.
- **`MemoryEventStore` no longer reuses a position after a restore** (#573). `append` numbered
  from the count of events held, so restoring positions 1 and 3 gave the next event position 3
  and the `EventId` of the one already there, and restoring 1 and 5 gave it 3, below the head.
  It now numbers from the last position held. A store that was never restored assigns the same
  positions as before.
- **An edge no longer sends small batches for the rest of its life after one refused push**
  (#591). A push refused as too large halves what `runner::Edge` offers. That used to be for
  good, though the refusal may be about one batch of heavily tagged events. The offer now doubles
  again after 16 pushes have landed, back to what the peer declares and the edge's own buffer
  allows. If that is refused, the next try waits for twice as many, up to 1,024, until the larger
  offer has held for 16 pushes.
- **`happenstance`: the counting examples no longer keep their total on `self`** (#560). The
  examples on `Projection`, `run_projection`, `run_fan_out`, `Policy` and
  `ConvergentProjection`, and two upgrade guides, stored `self.sold` as the read model. After a
  restart that overwrites the stored total, and after a retried chunk it counts an event twice,
  with no error either way. **If you copied one, change it and rebuild the view.** They now
  write one row per event, keyed by `Delivered::id`, and `Projection::apply` says that the
  runner neither saves nor rolls back a projection's own fields. No API changed.
- **`happenstance-cloudflare`: one pull no longer reads a gigabyte into the isolate** (#566). A
  pull asks the store for as many events as its limits allow and only then counts their bytes, so
  over a log of 1 MiB events it held every one: 94.6 MiB for 96 events under `workerd`, in an
  isolate that has 128 MB. The Durable Object's store now ends a page at 8 MiB of payload,
  tags and guards and says more is waiting: 7.4 MiB for the same pull. A write larger than that is
  still read whole, on a page of its own. A pull answers as before unless a page meets that bound
  first: a peer that declares a `max_batch_bytes` above 8 MiB, or a log whose tags and guards
  outweigh its payloads. `happenstance-sync`'s `WriteGroupStore::read_groups` now says that any
  store may end a page early, and that only `Waiting::Nothing` means the end of the log.
- **`happenstance-cloudflare` moves from `worker` 0.8.5 to `worker` 0.10** (#556).
  **Breaking.** No function of ours changes its name or its parameters, but `worker`'s types
  are in the public API (`SqlStorage::new`, `SqlStorage::from_state`, `JsThrow::from_error`,
  the `sync` feature's constructors and `serve_sync_request`, and the `worker` re-export), and
  0.8's types are not 0.10's. **To upgrade:** put `worker = "0.10"` in the application's
  manifest, and install `worker-build` 0.10.0 where 0.8 was pinned. A pinned
  `wasm-bindgen-cli` moves too, because `worker` 0.10 needs `wasm-bindgen` 0.2.131 or later.
  An ingest store no longer takes the state apart: pass `state.as_raw()` to
  `CloudflareIngestStore::from_object_state` where `State::_inner` and `State::from` were
  needed. Ingest reaches `transactionSync` through `worker`'s typed binding now; a storage
  without it is still refused at construction. `worker` 0.10 answers a Rust panic by ending
  the whole isolate, where 0.8's shim rebuilt the WebAssembly instance; that is `worker`'s
  behaviour and this crate leaves it alone. It still depends on `chrono` (#496).
- **Five dependency lower bounds are raised to what `worker` 0.10 requires** (#556), because
  nothing lower resolves beside `happenstance-cloudflare` and the workspace declares each
  floor once. No upper bound moved, and the committed `Cargo.lock` already met every new
  floor. An application whose own lockfile holds an older version needs a `cargo update` of
  that crate, whichever adapter it uses:
  - `serde` `1.0.194` → `1.0.230` and `serde_json` `1.0.140` → `1.0.157`.
  - `bytes` `1.10` → `1.12` (`happenstance-core`).
  - `futures-core` `0.3.31` → `0.3.34`.
  - `tokio` `1.38` → `1.55` (`happenstance-sqlite`, `happenstance-postgres`). This changes one
    failure: a `PgPool` that outlives the runtime it was opened on no longer hangs or times out.
    `tokio` now refuses the dead socket, so the pool replaces the connection or the query fails
    at once. The advice stands: keep that runtime alive as long as the pool (ADR-0081).

### `0.9.0` trace

Every break `0.9.0` carries, each with the decision that caused it. **Run:** `cargo semver-checks
--baseline-version 0.8.0 --release-type minor` (0.52.0) over the nine crates on 2026-12-31. Six
lints fire, in two crates: T1's and T2's in `happenstance-cloudflare`, where no call a consumer can
have written stops compiling, and H7's and H14's in `happenstance-sync`. The other rows are hand
rows: a behaviour, a privilege or a dependency's type, which no lint sees, and H4, because the tool
has no lint for a changed return type.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| T1 | `happenstance-cloudflare` | `sync_http::serve_sync_request` takes one generic parameter, was none (`function_requires_different_generic_type_params`); it is inferred from the peer, and a function with none could not be called with any | tool | #577 | Changed |
| T2 | `happenstance-cloudflare` | `send_shape`, this crate's own compile checks, is `#[doc(hidden)]`, so its items are outside the semver promise (`function_now_doc_hidden`, `struct_now_doc_hidden`); every path in it still compiles | tool | ADR-0066 §5 (#578) | Changed |
| H1 | `happenstance-sqlite`, `happenstance-postgres`, `happenstance-neon`, `happenstance-cloudflare`, `happenstance-sync` | an ingested group whose guard carries `after` is recorded with no guard, so `read_groups` returns `None` for it where it returned the guard (behaviour) | hand | ES-29, SY-6, [ADR-0114](.kb/decisions/0114-es-6-es-29-and-es-31-get-their-rules.md) (i) (#536) | Changed |
| H2 | `happenstance-sync-testkit` | new rules that can turn a passing adapter red: the write-group family's `wire_condition_with_after_is_refused` (SY-6, ES-29; #536), which fails a store that keeps a position-relative guard, the ingest family's `two_peers_disagree_on_total_order` (SY-19; #535), and the peer family's `resume_survives_a_dropped_peer_handle` (SY-16; #535), `undecodable_bytes_survive_the_peer` (SY-35; #535) and `a_pull_never_stalls_behind_an_oversized_group` (SY-41; #565), whose capability `OVERSIZED_GROUP` a fixture must support or decline in its own words. A new rule is a minor for this crate; pin it exactly (behaviour, testkit) | hand | ADR-0114, ADR-0123, ADR-0128, #458, #565 | Added |
| H3 | `happenstance-sqlite` | with the `sync` feature on, every connection runs `synchronous = FULL` and `fullfsync = ON`, and `connection::SYNCHRONOUS` is `2`, was `1`; an append waits for the disk (behaviour) | hand | [ADR-0122](.kb/decisions/0122-a-replicating-sqlite-store-syncs-every-commit.md) (#572) | Changed |
| H4 | `happenstance-core`, `happenstance` | `MemoryEventStore::restore` returns `Result<Self, InvalidSnapshot>` where it returned `Self` | hand | the owner, on #573 | Changed |
| H5 | `happenstance-cloudflare` | the `worker` types in the public API are `worker` 0.10's, so an application on 0.8 no longer compiles against it (public dependency) | hand | the owner, 2026-12-30 (#556) | Changed |
| H6 | `happenstance-sync`, `happenstance-neon` | a pulled batch may carry one write group over the peer's declared `PeerLimits`, alone, where the pull came back empty (behaviour) | hand | SY-41, [ADR-0123](.kb/decisions/0123-an-oversized-group-is-sent-alone.md) (#565) | Fixed |
| H7 | `happenstance-sync` | `Ingested` and `runner::Stepped` are no longer `Copy` (`derive_trait_impl_removed`) | tool | SY-42, [ADR-0124](.kb/decisions/0124-a-reused-identity-is-reported-not-refused.md) (#572) | Changed |
| H8 | `happenstance-sync-testkit` | a new rule in the ingest family that turns every store that skips a reused identity in silence red, `a_reused_identity_is_skipped_and_reported` (SY-42) (behaviour, testkit) | hand | ADR-0124 (#572) | Added |
| H9 | `happenstance-postgres`, `happenstance-neon` | a store refuses any schema but version 4, so the migration must run before this build is deployed; once it has run, a `0.8` build's appends and ingests fail, and a role that only reads needs `SELECT` on the meta table (behaviour, privileges) | hand | the owner, on #579 | Changed |
| H10 | `happenstance-postgres` | a conditional append waits for other writers of what it names, under `lock_timeout`, where it ran `SERIALIZABLE` and retried; an `INSERT` into `event` of your own must go through migration 5's functions; a database that takes `EXECUTE` from `PUBLIC` must grant them (behaviour, privileges) | hand | [ADR-0121](.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md) (#586) | Fixed |
| H11 | `happenstance-neon` | a conditional append waits for other writers of what it names, under `lock_timeout`, where it ran `SERIALIZABLE` and retried; `NeonConfig::isolation` changes nothing; an `INSERT` into the event table of your own must go through migration 5's functions; a database that takes `EXECUTE` from `PUBLIC` must grant them (behaviour, privileges) | hand | [ADR-0121](.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md) (#587) | Fixed |
| H12 | `happenstance-testkit`, `happenstance-sync-testkit` | three new rules that turn a store red whose condition holds only against other conditional appends: `a_guard_holds_against_a_concurrent_unconditional_append` and `a_guard_holds_against_a_one_way_overlap` in the concurrency family, and `a_guard_holds_against_a_concurrent_ingest` in the ingest family (behaviour, testkit) | hand | ES-25, [ADR-0121](.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md) (#588) | Added |
| H13 | `happenstance-testkit` | a new rule, `a_stopped_writer_never_lands_beneath_an_observed_position`, that skips until a fixture supports `Fixture::STOPPED_WRITER`; a check of your own that lists every capability a run may skip under needs the new name (behaviour, testkit) | hand | ES-10, [ADR-0121](.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md) (#589) | Added |
| H14 | `happenstance-sync` | `WireError::UnsupportedFormatVersion` has `oldest` and `newest` and no `supported` (`enum_struct_variant_field_added`, `enum_struct_variant_field_missing`); a message at a newer format version is class `Park`, was `Stop` (signature, behaviour) | tool, hand | [ADR-0125](.kb/decisions/0125-a-build-reads-a-range-of-wire-versions.md), WF-13 (#574) | Changed |
| H15 | `happenstance-testkit` | a new rule that can turn a passing adapter red, `a_fixture_that_trails_its_own_appends_can_settle`: a fixture that declines `READ_YOUR_OWN_WRITES` and never settles fails it, where it had a green run of skips. A new rule is a minor for this crate; pin it exactly (behaviour, testkit) | hand | [ADR-0126](.kb/decisions/0126-a-declining-fixture-must-settle.md), CF-46 (#580) | Added |
| H16 | `happenstance` | `run_projection` and `run_fan_out` return `ProjectionError::Rebuilding` for a checkpoint an application committed as `Rebuilding`, where they resumed it and marked it `Live` (behaviour) | hand | PS-24, the owner, 2026-12-31 (#596) | Changed |
| H17 | `happenstance` | `testing::given(..).when(..)` returns `CommandError::OutsideBoundary` or `CommandError::Encode` for events that `commit` would refuse, where the test passed (behaviour, tests only) | hand | the owner, 2026-12-31 (#590) | Changed |
| H18 | `happenstance-testkit` | a new projection rule that can turn a passing adapter red, `a_large_position_is_kept_exactly`: a store that rounds or refuses a checkpoint position near `i64::MAX` fails it. A new rule is a minor for this crate; pin it exactly (behaviour, testkit) | hand | PS-40 (#672) | Added |

## [0.8.0] — 2026-11-20

**Breaking from `0.7.x`**: read [`docs/upgrading-to-0-8.md`](docs/upgrading-to-0-8.md)
before upgrading. Each break is labelled in place and traced at the end of this
section. SQLite, Postgres, Neon and the Durable Object each migrate their schema,
and nothing on the sync wire moves. SY-40 is
minted and frozen in this release (ADR-0110, ADR-0115). The four phase-21 audit
records ADR-0111..0114 are accepted, and phase 20 builds what they decide.

A typed projection's checkpoint is pinned to the event store it was built from
(#485, PS-40, [ADR-0109](.kb/decisions/0109-a-checkpoint-is-pinned-to-its-source-store.md)).
Resumed against a different store with the same projection store, a view used to
skip that store's events at or below its old checkpoint and apply
again the ones above it, in silence (`experiments/retention-reader`'s R1-4). It
now stops with `ProjectionError::SourceChanged` before it reads or applies
anything. **This is a breaking change to `happenstance`'s two runners**; read
[`docs/upgrading-to-0-8.md`](docs/upgrading-to-0-8.md). The pin changes no
schema: it is one more checkpoint row, under an id of its own.

A store that had events removed outside the port no longer takes them back, or
refuses them, when they are offered again (#483, #484, SY-40,
[ADR-0110](.kb/decisions/0110-a-removed-event-is-not-readmitted.md)).
`experiments/retention-reader` showed a restored edge re-admitting pruned foreign
events at the tail, so a projection applied them twice, and refusing a pruned own
event as `UnheldOwnIdentity`, which wedged the edge. Ingest now skips an event
whose identity the store has recorded as removed. This release's first part is
the oracle and the conformance rule; the four adapters follow, each with its own
entry below. **`happenstance-sqlite` migrates its file to schema
version 3 on open, and a `0.7` build refuses a migrated file**; upgrade every
process that opens a store before any of them opens it.
**`happenstance-postgres` and `happenstance-neon` add a migration 4, which
every process that ingests needs before it runs this build**: apply it, then
deploy.

### Added

- `happenstance`: `Source<'a, S>`, an event store paired with its `StoreId`, the
  identity a run's checkpoint is pinned to. `From<&MemoryEventStore>` builds one
  behind the `memory` feature; elsewhere `Source::new(&events, events.store_id())`.
- `happenstance`: `source_checkpoint_id`, the id a projection's pin is kept
  under: `name#digest`, beside PS-25's unchanged `name@digest`. Resetting it is
  the remedy for a refusal; the next run pins the store it reads.
- `happenstance`: `SourceMark`, the 63-bit fingerprint of a `StoreId` that the
  pin holds, non-zero and at most `i64::MAX` so every SQL adapter keeps it
  exactly. Its value for a given id is a promise, pinned by goldens.
- `happenstance`: `ProjectionError::SourceChanged { pin, recorded, found }` and
  `ProjectionError::RecordSource`, on a `#[non_exhaustive]` enum.
- `happenstance-postgres`, `happenstance-neon`, `happenstance-cloudflare`: an
  inherent `store_id` on each event store, behind no feature: one read of the
  identity row, never cached, so it follows a re-mint. It is what a typed
  view's `Source` is built from on these stores, where it used to need the
  `sync` feature's `IngestStore::store_id`, which now delegates to it (#485,
  485-Q4). Async and fallible on Postgres and Neon, fallible on Cloudflare.
- `happenstance-testkit`: `RecordingProjectionStore::failing_checkpoint_reads_of`,
  a second handle onto the same recording store whose reads of one checkpoint id
  fail, so a runner's refused pin or checkpoint read can be tested (#485,
  485-Q7). Additive.
- `happenstance`: PS-40's rule, `a_checkpoint_is_not_resumed_against_another_store`,
  a typed-layer test rather than a conformance rule, rejecting a runner with no pin, a pin never compared, and
  the identity folded into the main key; and `a_view_refuses_another_sqlite_file`
  on two real SQLite files.
- `happenstance-sync`: `MemoryIngestStore::remove`, behind `memory`, the
  oracle's removal outside the port. It removes the events at the positions
  named, records each removed identity, keeps the position allocator where it
  was (ES-38), and returns how many it removed. Its ingest skips a recorded
  identity, foreign or own, and counts it in `Ingested::skipped` (SY-40).
- `happenstance-sync-testkit`: `IngestFixture::REMOVAL`,
  `IngestFixture::remove_outside_port` and `UNSTATED_INGEST_REMOVAL`, defaulted
  to declined, so an existing fixture compiles and reports the new rule as a
  skip. `MemoryIngestFixture` grants it.
- `happenstance-sync-testkit`: SY-40's rule, `a_removed_event_is_not_readmitted`,
  in the ingest family. It rejects a store that re-admits a removed foreign event,
  one that refuses a removed own event, one that skips every unheld own claim once
  anything was removed, one that keeps its record per handle, and one that
  compensates a group of removed and held events. **A new rule is a minor for
  this crate; pin it exactly.** It runs only against a fixture that grants
  `REMOVAL`, so no adapter's CI turns red until that adapter grants it.
  **SY-40 is `[FROZEN]`** (ADR-0115). It was minted provisional, and the rule has
  since run green, not declined, on all five adapters that implement ingest,
  Neon against a live endpoint among them.
- `happenstance-sqlite`: the removal record (#483, #484, SY-40). Migration 3
  adds a table, `event_removed`, and an `AFTER DELETE` trigger on `event` that
  records the origin identity of every row deleted from the file, by any client.
  Ingest skips a recorded identity, own or foreign, and counts it in
  `Ingested::skipped`: it burns no position, a call that lands nothing still
  leaves the file byte-identical (#359), and an own claim the store never held is
  still refused (SY-38). The probe runs only once the record holds a row, and
  seeks its primary key. The ingest fixture grants `REMOVAL`, so the mounted
  ingest family runs `a_removed_event_is_not_readmitted`, and
  `tests/pruned_replica.rs` holds `experiments/retention-reader`'s three R2-dst
  scenarios as regression tests, fixed, with their control.
- `happenstance-cloudflare`: the removal record (#483, #484, SY-40). `migrate`
  creates a table, `event_removed`, and an `AFTER DELETE` trigger on `event`,
  `event_record_removal`, that records the origin identity of every event
  deleted from the log by any statement the object runs; a namespaced log gets
  its own pair under its prefix. Ingest skips a recorded identity, own or
  foreign, and counts it in `Ingested::skipped`: it is dropped before it is
  staged, so it spends no position, and an own claim the object never held is
  still refused (SY-38). One `EXISTS` per ingest call while the record is
  empty, and a point lookup on its key per event once it is not. Like the
  write-group columns there is no schema marker: an older build ignores the
  table and re-admits what it ingests, so deploy this build to every writer of
  an object before it serves replication again. The ingest fixture, and
  `harness/workerd`'s, grant `REMOVAL`, so `a_removed_event_is_not_readmitted`
  runs on the gate's Node host and under `workerd`.
- `happenstance-postgres`: the removal record (#483, #484, SY-40). Migration 4,
  `migration::MIGRATION_4`, adds a table, `event_removed`, and a `BEFORE DELETE`
  row trigger on `event`, `event_record_removal`, that records the origin
  identity of every row deleted from the log, by any client and whatever its
  `search_path`. Every ingest takes `LOCK TABLE event_removed IN SHARE MODE` in
  its first round trip, which is still one round trip, so a removal and an
  ingest wait for each other rather than race; once the record holds a row, the
  ingest reads the recorded identities among the offered ones and drops them
  before writing. A dropped event draws no position, counts in
  `Ingested::skipped`, and an own claim the store never held is still refused
  (SY-38). The ingest fixture grants `REMOVAL`, so the mounted ingest family runs
  `a_removed_event_is_not_readmitted` under `live-postgres`, and the restore
  family's fixture rolls the record back with the log, as a real restore does.
- `happenstance-neon`: the removal record (#483, #484, SY-40).
  `migration::MIGRATION_4` creates the table, `<event table>_removed`, and
  `migration::removal_trigger_statements` builds the `BEFORE DELETE` trigger
  and its function as two whole statements, because the migration splitter
  would cut a `plpgsql` body in half. The ingest request is still one round
  trip, now of four statements: `LOCK TABLE ... IN SHARE MODE` first, and an
  ingest statement that anti-joins the record before its `INSERT`. The ingest
  fixture grants `REMOVAL`, so the rule runs under `live-neon`.
- `happenstance-neon`: `migration::removal_record_request(&config)`, a new
  public function that returns migration 4 whole, the table and the trigger
  statements, as one request. Sending `MIGRATION_4` through `migration::request`
  alone creates the table and no trigger, so ingests lock it and succeed while
  nothing records a removal; this is the request to send. Additive.
- `happenstance-postgres`, `happenstance-neon`: the trigger's function is
  `SECURITY DEFINER SET search_path = pg_catalog, pg_temp`, with `EXECUTE`
  revoked from `PUBLIC`, so a role that deletes needs nothing on the record. A
  role that ingests needs `SELECT, UPDATE` on it (`SELECT, MAINTAIN` on
  Postgres 17), because `LOCK ... IN SHARE MODE` needs one of `UPDATE`,
  `DELETE`, `TRUNCATE` or `MAINTAIN`. Both READMEs say so, and that an open
  transaction holding a `DELETE` holds every ingest under the default
  `lock_timeout = 0`.
- `happenstance-postgres`, `happenstance-neon`: SQLSTATE `55P03`
  (`lock_not_available`) is classified as transient, so an ingest that gives up
  waiting on a removal under a `lock_timeout` is retried rather than stopping
  an edge.
- **`happenstance-sync-testkit`: `IngestFixture::MAX_EVENTS_PER_BATCH`** and the
  ingest rule **`ingest_holds_the_call_to_its_events_per_batch_ceiling`** (VT-24;
  #379). A store that declares an events-per-call ceiling is held to it over the
  whole `ingest` call, every group and every compensation counted together. A
  call exactly at the ceiling lands. A call one event over, spread across groups
  or over only because of its compensation, is refused as
  `IngestError::ExceedsStoreLimit { limit: EventsPerBatch, len }`, with `len` the
  call's length and nothing written. The const defaults to `None`, so an existing
  fixture still compiles, and a fixture that declares nothing reports the rule
  **skipped** with `NO_EVENTS_PER_BATCH_LIMIT` and
  `NO_EVENTS_PER_BATCH_LIMIT_REASON`. A ceiling at or above
  `MAX_PROVOKED_BATCH_EVENTS` (4,096) is not exercised. VT-24's floor stays with
  `bulk_ingest_is_idempotent_in_bounded_round_trips`. It rejects a store that
  holds each group to the ceiling apart, one that leaves the compensation out,
  one that refuses a call exactly at the ceiling, and one that writes the call
  and then refuses it. **A new rule is a minor for this crate; pin it exactly.**
  The ingest fixtures of `happenstance-sqlite`'s spike (256),
  `happenstance-postgres` (256), `happenstance-neon` (128),
  `happenstance-cloudflare` (1,024) and `harness/workerd` now declare their
  stores' ceilings and run it.
- `happenstance-sync-testkit`: `ingest_holds_the_call_to_its_tags_per_batch_ceiling`
  now checks VT-36's reachable half before it writes, closing the gap its
  documentation named under "Not checked: the call's length". When a fixture
  declares `MAX_EVENTS_PER_BATCH`, `ceiling + 1` tags must fit in that many
  events of at most `MAX_TAGS_PER_EVENT` tags, or the declaration is a VT-36
  violation. A coherent declaration too tight for the rule's own spread reports
  the rule skipped with `TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON`. Before this
  change, such a store failed the rule naming the wrong limit.
- `happenstance`: `Projection::scopes`, a provided method returning `&[Tags]`,
  so one projection can follow several tag sets at once, such as every case one
  owner holds (PS-41, the owner's call D3 = A). Both runners read the union:
  one query item per scope, each over the projection's `EVENT_TYPES`, so an
  event matching any scope is applied once, in log order. The default is
  `scope()` alone, so a projection that does not override it reads and keys
  its checkpoint exactly as before. Adding or dropping a scope changes
  `checkpoint_id` and `source_checkpoint_id`, and the view replays from the
  start (PS-25); their order and a repeat do not. An empty slice is refused
  before anything is read, as `ProjectionError::Boundary` holding
  `InvalidQuery::NoItems`. A wrapper projection that forwards `scope()` should
  forward `scopes()` too. PS-41's rule, `several_scopes_are_one_query`, is a
  typed-layer test in `crates/happenstance/tests/projection_scopes.rs`, held
  against both runners and against a runner reading `scope()` alone and one
  dropping the event types.
- **`happenstance-sync-testkit`: SY-33's rule,
  `refusal_is_never_condition_derived`**, in the sync peer family (#465).
  SY-33 was frozen naming it, and it had never been written. It drives every
  refusal the fixture declares through `SyncFixture::refusals` twice on one
  handle, once on the fresh receiver and once after the rule has grown its
  log, and requires each to be answered the
  same: accepted, or refused with the same `FailureClass`. In between it pushes a
  guarded claim, a seed of a rival claim that guard names and unrelated events,
  the claim again and the claim's shape from a fresh origin, each held to the
  claim's first answer. Only refusals are compared, never acks. SY-38's
  own-identity refusal is never provoked: the rule's origins are its own. It
  rejects a peer that refuses an event it already holds, one that refuses a
  group whose guard its log violates, which SY-1's rule rejects too, the same
  peer made careful enough to skip a re-delivery first, which only the
  fresh-origin probe catches, and one whose oversized-push refusal is `Split` on an empty log and `Stop` once it
  holds anything, in `tests/wrong_refusals.rs`. `SyncFixture` is unchanged, so
  every existing fixture runs the rule with no edit: it is green on
  `MemorySyncPeer`, the KV-capped, `!Send`, remote and store peers, and mounted
  for the Durable Object, `harness/workerd`, and the Postgres and Neon peers
  under `live-postgres` and `live-neon`. **A new rule is a minor for this crate;
  pin it exactly.**
- **`happenstance-sync-testkit`: SY-2's authoring half,
  `the_losing_event_is_never_read_unresolved`**, in the ingest family (#320).
  The rule mounts the seat family's merge rule through the shipped
  `runner::Adjudicate` hook and has it answer a conflicting claim with a
  reversal. It hands the store the claim and the reversal as the runner does,
  in one `IngestGroup`. While that ingest is pending, the rule reads the log on
  a second handle each time the ingest yields. No read may show the losing
  claim without its reversal, and the read after the ingest must show both. It
  rejects compensate-after-commit inside the store, the in-call form of what
  SY-2's `Rejects` names: one that commits the losing
  event, awaits, and only then commits the compensation. Nothing fails, and
  the log is right once the call returns, so SY-30's rule reached that store
  only when its fixture could arm a fault (`tests/wrong_ingest_stores.rs`,
  `Mistake::CompensatesAfterCommit`). The reader shares the ingest's task
  rather than running in its own, so the rule needs no runtime and no `Send`
  bound. A store that never yields in the middle of a call has no gap to be
  read in. SY-2's `Rule:` line names the rule, and SY-2 cites a new
  contract-level case, E2E-62. Both are a repair to the frozen clause, not an
  amendment, so SY-2 leaves `CF36_UNDISCHARGED`. `IngestFixture` is unchanged,
  so every existing fixture runs the rule with no edit. **A new rule is a
  minor for this crate; pin it exactly.**

### Changed

- **Breaking: `happenstance`: `run_projection` and `run_fan_out` take a
  `Source<'_, S>` as their first argument, in place of `&S`.** Over a memory
  store the change is `(&events).into()`. The first run of a view records its
  source under `source_checkpoint_id` with an empty commit, before the stream
  opens; a later run whose source differs stops with `SourceChanged`, and in a
  fan-out stops only that view (PS-29). A `0.7.x` checkpoint with no pin is
  adopted by the store its first `0.8` run reads, so **run that first run
  against the store each view was built from.**
- **Breaking (behaviour): `happenstance`: a run performs one more
  `ProjectionStore::checkpoint` read per view, and a view's first run under
  `0.8` one more `begin` and `commit`, even when it has nothing to apply.** A
  store that counts its calls sees them.
- `happenstance-sync-testkit`: the convergence suite builds its runs' `Source`
  from each log's own `store_id`. No rule's verdict changes.
- `happenstance-sync-testkit`: SY-7's and SY-10's ingest rules keep each
  fixture alive until the store connected from it drops, so a fixture that tears
  its backing down on drop no longer does so under a live handle (#500). No
  rule's verdict changes.
- `happenstance-sync`'s runner tests: SY-34's log assertion now fails a wrong
  runner, a `MiniEdge` that rolls its own events back when a push is refused,
  where the specification had only argued that it would (#487, ADR-0108's open
  point C). No rule's verdict changes.
- **Breaking (testkit): `happenstance-sync-testkit`: `sync_declensions_are_stated`
  checks `SyncFixture::COMPACTION` as well as `REOPEN`** (#480, CF-18). A
  fixture that inherits `COMPACTION`'s default declension, in
  `UNSTATED_COMPACTION`'s words, now fails the test `sync_peer_conformance!`
  emits, as one silent on `REOPEN` already did. Write the constant on the
  `impl`, with your peer's own reason, or declare it supported. Every fixture
  in this workspace states one: the Postgres, Neon and Cloudflare peer
  families, the local, remote and store mounts, and the `workerd` harness,
  whose tolerated SY-32 skip is now keyed on its fixture's own words.
- **PS-40 is minted `[PROVISIONAL]`**, falsified by callers handing the runner
  an identity that is not the store's.
- **Breaking (schema): `happenstance-sqlite`: `SCHEMA_VERSION` is 3, was 2.**
  `open`, `open_on` and `open_in_memory` apply migration 3 to a file at 2 and
  raise its marker in the same transaction; `new`, which never migrates, refuses
  a file at 2 with `SchemaNeedsMigration { found: 2, required: 3 }`; and a `0.7`
  build refuses a file at 3 with `UnsupportedSchemaVersion`. Rows deleted before
  the migration are not recorded, and the README gives the `INSERT` that records
  one by hand. See [`docs/upgrading-to-0-8.md`](docs/upgrading-to-0-8.md#a-sqlite-store-migrates-to-schema-version-3-h4).
- **Breaking (schema): `happenstance-postgres`: migration 4, and
  `SCHEMA_VERSION` is 3, was 2.** Every ingest locks `event_removed` first, so
  this build's first ingest against a schema without migration 4 fails with an
  undefined table: run `migration::apply`, then deploy. Appends do not read the
  record. An older build keeps working against a migrated schema, but its
  ingest ignores the record. See
  [`docs/upgrading-to-0-8.md`](docs/upgrading-to-0-8.md#postgres-and-neon-add-the-removal-record-h5-h6).
- **Breaking (schema): `happenstance-neon`: migration 4 and its trigger.** As
  Postgres: send `migration::removal_record_request(&config)` after migrations
  1 and 3, then deploy. An ingest answer is now read from its second result set, after
  the lock's.
- **PS-41 is minted `[PROVISIONAL]`**, with E2E-60, falsified by a projection
  that needs different event types under different scopes.
  `ProjectionError::Boundary` and `InvalidCheckpointId::Query` were documented
  as unreachable; an empty `scopes` now reaches them, and their docs say so.
- **SY-40 is minted `[PROVISIONAL]`** by ADR-0110, and the frozen
  SY-1 and SY-38 are amended by it: a removed event is SY-1's second exception,
  and SY-38's refusal no longer covers an identity the store has recorded as
  removed. SY-11 and ES-39 point at it. `happenstance-sync`'s docs on
  `Ingested::skipped`, `IngestStore` and `IngestError::UnheldOwnIdentity` say so.
- **CF-36's recorded breaches go from thirteen to three** (#100, #320). VT-21 and
  WF-9 cite a new contract-level case, E2E-61, in place of the mesh case
  E2E-42. E2E-42 is `contract (sync)` now, because `sync_model_conformance!`
  runs it against one adapter's fixtures, and that discharges seven `SY`
  clauses. PS-29, PS-30 and SY-34 oblige a runner the workspace ships rather
  than an adapter, and stay recorded for phase 21 to decide. SY-2 left with
  its authoring rule (#320).
  No normative text changes.

### `0.8.0` trace

Every break `0.8.0` carries, each with the decision that caused it. The table was
begun on 2026-11-16 against `phase-21-prep` at `5f71d44` with #485 applied, and
completed for the release on 2026-11-20.
It has **hand** rows only, found by reading every entry above for a changed
signature, a removed or renamed item, a changed value or a changed refusal.

**Run:** `cargo semver-checks check-release --workspace --baseline-version
0.7.0 --release-type minor` (0.50.0) on 2026-11-20, against `phase-21-prep`
before the version bump: 196 checks pass in each of the nine crates, and no lint
fires, so there are no **T** rows. That tool has no lint for a changed parameter
type, which is why H1 is a hand row.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| H1 | `happenstance` | `run_projection`'s and `run_fan_out`'s first parameter is `Source<'_, S>`, was `&S` (signature) | hand | PS-40, ADR-0109 (#485, 485-Q1) | Changed |
| H2 | `happenstance` | a run against a store other than the one its checkpoint was built from returns `ProjectionError::SourceChanged`, where it resumed; a `0.7.x` checkpoint is adopted on its first run (behaviour) | hand | PS-40, ADR-0109 (#485, 485-Q2, 485-Q3) | Changed |
| H3 | `happenstance` | a view's first run commits its pin with an empty batch, and every run reads it, so a `ProjectionStore` sees one more `checkpoint` call per run and one more `begin` and `commit` per view (behaviour) | hand | ADR-0109 (#485) | Changed |
| H4 | `happenstance-sqlite` | `SCHEMA_VERSION` 2 → 3: a file this release opens is migrated and refused by a `0.7` build, and `new` refuses a file at 2 (value, schema) | hand | SY-40, ADR-0110 (#483, #484, D-3) | Changed |
| H5 | `happenstance-postgres` | `SCHEMA_VERSION` 2 → 3, and every ingest locks migration 4's `event_removed`, so this build's first ingest against a schema without it fails with an undefined table: migrate, then deploy; an ingest role needs `SELECT, UPDATE` on `event_removed` (or `SELECT, MAINTAIN` on 17), a deleting role nothing more (value, schema, privileges) | hand | SY-40, ADR-0110 (#483, #484, D-3) | Changed |
| H6 | `happenstance-neon` | as H5, through `migration::removal_record_request`: migrate, then deploy; the same grants, on `<event table>_removed` (schema, privileges) | hand | SY-40, ADR-0110 (#483, #484, D-3) | Changed |
| H7 | `happenstance-sync-testkit` | `sync_declensions_are_stated`, emitted by `sync_peer_conformance!`, fails a fixture that inherits `SyncFixture::COMPACTION`'s default declension (behaviour, testkit) | hand | CF-18 (#480) | Changed |
| H8 | `happenstance-sync-testkit` | new rules that can turn a passing adapter red: VT-24's events-per-call ceiling (#379), SY-33's `refusal_is_never_condition_derived` (#465), SY-2's `the_losing_event_is_never_read_unresolved` (#320) and SY-40's `a_removed_event_is_not_readmitted` (#483, #484). A new rule is a minor for this crate; pin it exactly (behaviour, testkit) | hand | CF-22, ADR-0110 | Added |

**Not breaks, recorded so the absence is a decision:** `SourceChanged` and
`RecordSource` are new variants on the `#[non_exhaustive]` `ProjectionError`,
and `progress()` reports `Progressed::default()` for both; what changes for a
caller is which runs produce them, and H2 is that. `Source`, `SourceMark` and
`source_checkpoint_id` are new items. `checkpoint_id` and PS-25's goldens are
unchanged, so no `0.7.x` checkpoint is orphaned. The adapters' new inherent
`store_id` shadows `IngestStore::store_id` in method-call syntax on
`PostgresEventStore` and `NeonEventStore`, with the same signature and the same
answer, so a call written against the trait compiles and behaves unchanged.
`Projection::scopes` is a provided method, which semver counts as a minor
change: an existing implementation compiles and derives the same query and the
same ids. The one way it can bite is a type that also has a method named
`scopes` from another trait in scope, where a method call becomes ambiguous.


## [0.7.0] — 2026-11-16

Phase 14: what a store may forget, and what a peer does about it. The sync
runner gains its adjudication hook, `runner::Adjudicate`: a merge rule mounted
on an edge or on a `StoreSyncPeer` that decides each incoming group's
compensation, which the runner lands with the group in one write (SY-7, SY-10).
A far side that has forgotten history an edge has not reached now refuses with
a fifth failure class, `Reseed`, and the edge stops on
`StopCause::RetentionGap` rather than converging on a subset in silence
(SY-32); `MemorySyncPeer` can compact to stand in for such a peer.
`RemoteSyncPeer` refuses an over-limit push before sending it.
`happenstance-testkit` gains CF-27's completeness instrument,
`WithholdingStore`, a removal capability on `Fixture`, and ES-38's and ES-40's
rules over history removed outside the port, which all four real adapters'
fixtures run. ES-39 freezes as the refusal: the port does not report
completeness (`experiments/retention-reader`). Seven clauses are `[FROZEN]`
(ADR-0108), and 38 of the 39 `SY` clauses are now frozen.

**This is a breaking release from `0.6.x`, and the breaks are behaviour, not
signatures.** Nothing on the wire or in any schema changes, so peers need not
upgrade together and no store migrates. If you replicate,
`SyncError::BelowRetentionFloor` is class `Reseed`, not `Stop`, so the runner
stops on `StopCause::RetentionGap` where it stopped on `StopCause::Failure`;
`MemorySyncPeer::with_limits` no longer echoes a `retention_floor` it was
handed; and `RemoteSyncPeer::push` refuses a batch its declared limits do not
admit with a new `RemoteError` variant, where it used to send it and surface
the far side's refusal through `RemoteError::Exchange`. An adapter author
takes new rules in both testkits, and a sync peer fixture must state its new
`REOPEN` capability, or the emitted declension check fails. Every new type
parameter is defaulted and every enum that grows was `#[non_exhaustive]`, so
code written against `0.6.0` compiles unchanged. `happenstance`,
`happenstance-core` and the four adapters change no public item. The
[`0.7.0` trace](#070-trace) at the end of this section lists every break with
the decision behind it. All nine crates move to `0.7.0` together.

### Added

- `happenstance-sync`: the runner's adjudication hook (#450). A merge rule is
  a `runner::Adjudicate` (with `runner::SendAdjudicate` for the `Send`
  flavour): asked once per incoming group, with the groups before it in the
  same batch, for the compensation the group lands with. It decides and never
  writes; the runner lands each group and its compensation in one write
  (SY-2). `runner::Accept`, which judges nothing, is the default everywhere.
  A rule is mounted at one of an edge's two ingest sites, and that is the
  direction it judges (SY-10): `Edge::with_adjudicator` for what an edge
  pulls, so a hub that drives its own edge adjudicates what it pulls, and
  `StoreSyncPeer::with_adjudicator` for what a far side is pushed, served
  through the new `serve_sync_adjudicated`. A rule that cannot decide fails
  the step in the new `Phase::Adjudicate`, as `StepError::Adjudicate` or
  `StorePeerError::Adjudicate`, with nothing written. **Additive only**: the
  new type parameters are defaulted (`Edge<R, A = Accept>`,
  `StoreSyncPeer<S, I, A = Accept>`, `StepError<P, R, I, A = Infallible>`,
  `StepFailure<P, S, A = Accept>`, `StorePeerError<R, W, A = Infallible>`,
  `ServeError<R, W, A = Infallible>`), `serve_sync` keeps its two, and code
  naming any of them as `0.6.0` did compiles unchanged. `Infallible` now
  implements `Classify`.
- `happenstance-sync-testkit`: `only_the_adjudicator_compensates` (SY-7) and
  `directional_merge_rules_compose` (SY-10) mount their merge rules through
  the shipped `Adjudicate` hook and `Accept`, rather than a private enum of
  their own. No rule's verdict changes against any store (#450).
- `happenstance-sync-testkit`:
  `convergence_rules::convergent_projection_cannot_observe_local_position`
  (SY-21), the rule SY-21's Rule line has named since phase 18 (#457). It runs
  a projection declared `happenstance::ConvergentProjection` over one arrival
  order numbered twice, densely from the first position and offset with gaps,
  one event per commit, and requires byte-identical read models. `Delivered`
  already withholds the position. The rule compares read models, so any
  channel that lets the local numbering reach them fails it; the one the port
  a fold is given offers is its store's checkpoint. SY-21's text forbids the
  position only in the value a fold folds over, so the rule takes a reading:
  a fold may read its checkpoint but must not let it reach the read model.
  `tests/wrong_projections.rs` fails a fold that writes its checkpoint into
  its read model, which SY-20's rule passes, and shows that every fold SY-20's
  rule fails passes this one. Joins `for_each_convergence_rule!`. The
  convergence family has no mounting macro, so no adapter or fixture goes red;
  a projection author calls the rule over a `ConvergenceFixture` of their own.
- `happenstance-testkit`: `WithholdingStore` and `WithholdError`, CF-27's
  completeness instrument (#144). A decorator over any `EventStore` that holds
  a suffix or a scattered retained set of the inner store's log: a withheld
  event is never read, `head` skips it, `contains_event_id` denies it, and an
  append condition only it would violate passes (ES-40). It reports what it
  withholds through its own `withheld()`, never through an `EventStore` method
  (ADR-0028). Built to reject a projection runner or ingest path that infers
  completeness from a port value. The whole suite runs against it with its
  prior history withheld, and the outcome of every rule is recorded in
  `tests/completeness_instrument/pass_list.txt`, asserted by
  `instrument_report_is_accurate_and_the_suite_cannot_tell` beside three wrong
  instruments it rejects. Additive: no rule joins any family, so no adapter
  goes red.
- `happenstance-sync`: a retention gap is reported, not silent (SY-32, #158).
  A fifth failure class, `FailureClass::Reseed`, for a far side that has
  forgotten history an edge's resume token has not reached. The runner never
  compares a token with `PeerLimits::retention_floor` itself (tokens are
  opaque, and an `EventId` orders authorship within one origin, not
  forwarding): the peer refuses, and a pull or push failing with `Reseed`
  stops the edge with the new `StopCause::RetentionGap(runner::RetentionGap)`,
  carrying the far side's floor as it read at the refusal (a `Reseed` from
  any other phase stops on `StopCause::Failure`). `SyncStatus::retention_gap()`
  reads it back, derived from `state`, and `Edge::run` returns it without
  waiting. `MemorySyncPeer` stands in for a compacting peer:
  `compact_recorded_before(RecordedAt)` drops the longest prefix of its log
  recorded before the cutoff, `limits().retention_floor` then names the newest
  event forgotten, a pull from a token below it, **or from the start**, is
  refused with the new `MemoryPeerError::BelowRetentionFloor` (class
  `Reseed`, handing the token back), and `floor_token()` is the explicit way
  to accept the gap. Compaction forgets identities, so a re-push appends.
  **Additive only**: `FailureClass`, `StopCause` and `MemoryPeerError` are
  `#[non_exhaustive]`, and the wire is unchanged. Cloudflare's HTTP mapping
  carries `Reseed` as 400, which reads back as `Stop`: safe, not yet reported
  as a gap.
- **Breaking (CF-32): `happenstance-sync-testkit`:
  `retention_gap_is_reported_not_silent` (SY-32) joins the peer family.** It pushes a shore log one group per day on a test
  clock, keeps a stale token from day 10 and a recent one from day 70, has the
  fixture compact on a 90-day window on day 130, and holds the peer to a floor
  naming an event it forgot, a `Reseed` refusal of the stale token and of a
  pull from the start, and a recent token that resumes with exactly what came
  after it. `SyncFixture` gains `COMPACTION`, declined by default in
  `UNSTATED_COMPACTION`'s words, and a provided `compact_recorded_before`;
  `MemorySyncFixture` and `KvCappedFixture` support it. **Every other fixture
  compiles unchanged and reports the rule skipped.** A runner that fails on
  any skip goes red: this workspace's `workerd` harness did, and now tolerates
  this rule's skip with `UNSTATED_COMPACTION`'s reason and no other (D10)
  until its Durable Object can compact.
  `tests/wrong_retention.rs` carries seven wrong peers it rejects.
- **Breaking (CF-32): `happenstance-testkit`: a removal capability on
  `Fixture`** (#147). The
  defaulted `const REMOVAL: Capability`, declined in `UNSTATED_REMOVAL`'s
  words on `MID_BATCH_FAULT`'s precedent, and the provided
  `remove_outside_port(&self, &[SequencePosition]) -> impl Future<Output = Removed>`,
  through which a fixture deletes events from its store outside the port, as
  a retention job's raw `DELETE` does (ADR-0028). `Removed { Deleted, Nothing }`
  is what the method reports; the provided body answers `Nothing`. A new rule,
  `removal_outside_the_port_removes_exactly_the_named_events`, is its guard: a
  fixture that declares the capability must remove exactly the named events,
  interior and tail, from a handle the rule already holds, leave every survivor
  byte-identical, and stop reporting the removed identities as held. Four
  wrong fixtures in the testkit's own tests fail it (a forgotten override, an
  empty one, `DELETE … WHERE position >= ?`, and a rebuild from the
  survivors). A fixture that says nothing skips the rule with the testkit's
  reason and CF-18's emitted check accepts the silence, so no existing
  adapter's CI changes colour. `MemoryFixture` declines it in its own words: it
  allocates from its log's length, so a removal would reuse positions. This is
  what ES-38's and ES-40's rules (#151, #154) will stand on against the real
  adapters.
- `happenstance-sqlite`, `happenstance-postgres`, `happenstance-neon`,
  `happenstance-cloudflare`: the conformance fixture grants `REMOVAL` with a
  raw `DELETE` on the adapter's own storage, and a smoke test records that the
  `StoreId` survives a removal and the next append lands above the removed
  tail. No API change. The Cloudflare fixture's documentation says that a
  Durable Object wiped by `delete_all()` is a different store, with a new
  `StoreId` and positions restarting under it (VT-6, ADR-0086), not a removal.
- **Breaking (CF-32): `happenstance-testkit`: a new event-store rule,
  `positions_are_not_reused_after_removal`** (ES-38, #151), run by every fixture
  that grants `REMOVAL`. It removes the tail outside the port, then
  everything, and requires each next append to land above every position the
  store has ever assigned, `head` to name an event the store still holds (or
  be `None` once it holds none), and the removed identity to stay unheld. It
  detects an event table keyed by `INTEGER PRIMARY KEY` without
  `AUTOINCREMENT`, which hands a deleted tail's position out again (ES-38's
  named wrong implementation, measured on real SQLite in
  `happenstance-sqlite`'s migration test), a `head` read from the allocator
  rather than the rows, and a purge that rewinds the allocator with `TRUNCATE
  … RESTART IDENTITY`. A fixture that declines `REMOVAL` skips it with its own
  reason, so no adapter that says nothing goes red. CF-27's instrument now
  grants `REMOVAL` by forwarding to `withhold`, and the rule passes there by
  delegation.
- **Breaking (CF-32): `happenstance-testkit`: a new event-store rule,
  `condition_over_removed_history_does_not_reject`** (ES-40, #154), run by every
  fixture that grants `REMOVAL`. It removes the only event a condition
  matches, outside the port, and requires the conditional append to be
  admitted (ADR-0028's vacuous pass), while conditions over the events on
  either side of the hole still refuse. It detects a soft delete whose
  condition path still sees the removed rows, a store that refuses every
  condition once it knows it has been pruned (E2E-47's fail-closed outcome,
  which ADR-0028 rejects for 1.x), and a store that stops evaluating
  conditions once it has lost history. A fixture that declines `REMOVAL` skips
  it with its own reason. It passes on CF-27's instrument and on
  `happenstance-sqlite`.
- `happenstance-core`: `AppendCondition`'s documentation names the rule that
  checks its vacuous pass over removed history. Documentation only.
- **Breaking (CF-32): `happenstance-sync-testkit`: a reopen capability on
  `SyncFixture`** (#448). The defaulted `const REOPEN: Capability`, declined in the new
  `UNSTATED_SYNC_REOPEN`'s words, and the provided
  `reopen(&self) -> impl Future<Output = Reopened>`, which answers
  `Reopened::Nothing`: `ProjectionFixture::REOPEN`'s shape, governed by CF-17
  in the same words. `ack_never_confirms_a_non_durable_event` (SY-31) now
  reopens a fixture that declares the capability, after the acking handle is
  dropped and before a fresh one reads back, and a reopen that answers
  `Nothing` is a violation naming `SyncFixture::reopen`. It detects a peer
  that keeps what it acknowledged in memory every handle shares, which a
  handle swap alone cannot see; `tests/wrong_reopens.rs` carries it, and
  records that the same peer passes under a fixture that declines. A fixture
  that declines runs the rule as before. `sync_peer_conformance!` now also
  emits `every_declined_capability_is_stated_by_this_fixture`
  (`sync_declensions_are_stated`, CF-18), which **fails a fixture that leaves
  `REOPEN` at the default declension**: the projection port's precedent, and
  the one change here an adapter outside the workspace must answer, with a
  one-line constant. Every fixture in the workspace states it.
- `happenstance-postgres`, `happenstance-neon`: the sync peer fixtures grant
  `REOPEN`. Postgres closes the fixture's pool and opens a new one onto the
  same schema; Neon drops its transport, client and read ledger and builds a
  new `LiveTransport` over the same `NeonConfig`. Test code only. The
  Cloudflare, in-memory, KV-capped, `!Send`, remote and store fixtures decline
  it in their own words. No API change.
- **`examples/two-devices-one-seat`: two devices, one seat, three files that
  agree.** A central store and two devices, each a `SqliteEventStore` on its
  own file, synced through `happenstance-sync`'s runner over `RemoteSyncPeer`,
  an in-process `Exchange` and `serve_sync`. Both devices sell the last seat
  offline, each through `commit`; central ingests both (SY-1), keeps its rule
  with one ordinary conditional append that refunds the sale that reached it
  last (SY-2), and every place converges on the same log and the same read
  model, read back after every handle is dropped. Central adjudicates by the
  application's convention: the example was written before the runner's
  adjudication hook (#450, above) was built. Registered in
  `xtask/src/proof.rs`, so the gate runs it.
- **A how-to page, [Sync a device to a central store](docs/sync-a-device.md).**
  One edge per device, a `StoreSyncPeer` behind `serve_sync` on the far side,
  what a failed step keeps, where the watermark is kept, and what happens when
  both sides wrote.

### Changed

- **Seven specification clauses are `[FROZEN]`** (#163,
  [ADR-0108](.kb/decisions/0108-phase-14s-clauses-are-frozen.md), accepted
  2026-11-16). No code changed. ES-39 freezes as the
  refusal: the port does not report completeness, and a caller must not infer it
  from any port value (`experiments/retention-reader`, #156); ES-40 (a condition
  over removed history passes vacuously), CF-27 (the completeness instrument),
  SY-7 and SY-10 (the adjudication hook, #450), and VT-36 (a runner `Split` on
  `TagsPerBatch` through the deployed Durable Object, #475). From `1.0.0`,
  loosening any of them is a major release. SY-32 (a retention gap is reported,
  not silent) freezes too, with the record accepting that no real peer compacts yet. The rule
  lines of ES-38, SY-3, SY-21 and SY-34 now name rules that exist.

- `happenstance-sync-testkit`: `directional_merge_rules_compose` (SY-10) no
  longer plays a refused push in its hub-and-spoke walk, a check no store
  could fail: the store is never told of a refusal, and no port the runner
  holds can roll it back. The walk now runs in the shipped `Edge::step`'s
  order, pull then push, and SY-34's refusal is held by `happenstance-sync`'s
  runner tests. No rule's verdict changes against any store (#441).
- **Breaking (behaviour): `happenstance-sync`: `SyncError::BelowRetentionFloor`
  states class `Reseed`, not `Stop`**: its remedy is a re-seed or an accepted gap, not
  configuration (#158).
- **Breaking (behaviour): `happenstance-sync`: `MemorySyncPeer::with_limits`
  no longer reports a `retention_floor` it was handed.** The floor its own compaction sets replaces
  it, `None` until then, because a floor a peer declares and does not enforce
  is the silent failure SY-32 forbids (#158).
- **Breaking (behaviour): `happenstance-sync`: `RemoteSyncPeer::push` (and so
  `SendPeer`'s over it) refuses a batch its declared `PeerLimits` do not admit **before** it encodes
  or sends anything (#452). It used to send it and let the far side refuse
  it. The refusal is one of three new `RemoteError` variants, mirroring
  `StorePeerError`'s and checked in the same order: `EventTooLarge` (`Park`),
  then `TooManyEvents` and `BatchTooLarge` (`Split`). It compiles unchanged,
  since `RemoteError` is `#[non_exhaustive]`, and the classes a runner acts on
  are the ones the far side's refusal already carried; code that matched the
  far side's refusal inside `RemoteError::Exchange` now sees the new variant. A client that declares
  wider limits than its far side still sends, and still reads the far side's
  refusal through `RemoteError::Exchange`. `StoreSyncPeer`'s refusals are
  unchanged: both halves now share one check. The workspace's own remote
  fixture declares that far-side refusal beside the local one, so SY-36's
  rule still sees a far side's class cross `serve_sync`.
### `0.7.0` trace

Every break `0.7.0` carries, each with the decision that caused it, written on
2026-11-16 against `phase-14` at `2c19afd1` merged with `main` (#468, #470). It
has **hand** rows only. Each was found by reading every entry above for a
changed signature, a removed or renamed item, a changed value or a changed
refusal, and by diffing the nine crates' `src/` against `v0.6.0` for changed
`pub` lines: none is removed, and every one that changes adds a defaulted type
parameter or a variant to a `#[non_exhaustive]` enum. `happenstance`,
`happenstance-core` and the four adapters have no change in `src/` beyond one
doc comment and test fixtures.

**Not run here:** `cargo semver-checks` is not installed on the machine that
wrote this table. Before tagging, run `cargo semver-checks check-release
--workspace --baseline-version 0.6.0 --release-type minor` on `phase-14` →
`main`'s merge commit. Any lint it reports that no row below covers becomes a
**T** row.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| H1 | `happenstance-sync` | `SyncError::BelowRetentionFloor` classifies as `FailureClass::Reseed`, was `Stop`, so an edge it stops ends on `StopCause::RetentionGap` where it ended on `StopCause::Failure`, and `Edge::run` returns at once (behaviour) | hand | SY-32, [ADR-0108](.kb/decisions/0108-phase-14s-clauses-are-frozen.md) (#158) | Changed |
| H2 | `happenstance-sync` | `MemorySyncPeer::with_limits` no longer reports the `retention_floor` it was handed: `limits().retention_floor` is `None` until the peer's own compaction sets it (behaviour) | hand | SY-32 (#158) | Changed |
| H3 | `happenstance-sync` | `RemoteSyncPeer::push`, and `SendPeer` over it, refuses a batch its declared `PeerLimits` do not admit before sending, with `RemoteError::EventTooLarge`, `TooManyEvents` or `BatchTooLarge`, where the far side's refusal arrived inside `RemoteError::Exchange`; the class is unchanged (behaviour) | hand | SY-36, SY-18 (#452) | Changed |
| H4 | `happenstance-sync-testkit` | `sync_peer_conformance!` emits `every_declined_capability_is_stated_by_this_fixture`, which fails a `SyncFixture` that leaves the new `REOPEN` at its default declension, and on `wasm32` names `::wasm_bindgen_test` as the ingest family's copy does; a fixture that grants `REOPEN` has `ack_never_confirms_a_non_durable_event` (SY-31) reopen it (behaviour; CF-32) | hand | CF-18, CF-17 (#448) | Added |
| H5 | `happenstance-sync-testkit` | the peer family gains `retention_gap_is_reported_not_silent` (SY-32), and `for_each_convergence_rule!` gains `convergent_projection_cannot_observe_local_position` (SY-21); the first skips on a fixture that leaves `COMPACTION` declined, so only a runner that fails on a skip goes red, as this workspace's `workerd` harness did (behaviour; CF-32) | hand | ADR-0108 (#158, #457) | Added |
| H6 | `happenstance-testkit` | the event-store family gains `removal_outside_the_port_removes_exactly_the_named_events`, `positions_are_not_reused_after_removal` (ES-38) and `condition_over_removed_history_does_not_reject` (ES-40), gated on the new `Fixture::REMOVAL`; a fixture that says nothing skips all three and the declension check accepts the silence, so only a runner that fails on a skip goes red (behaviour; CF-32) | hand | [ADR-0028](.kb/decisions/0028-what-a-store-may-forget.md), ADR-0108 (#147, #151, #154) | Added |

**Not breaks, recorded so the absence is a decision:** `FailureClass::Reseed`,
`StopCause::RetentionGap`, `Phase::Adjudicate`, `StepError::Adjudicate`,
`StorePeerError::Adjudicate` (which `ServeError::Peer` carries),
`MemoryPeerError::BelowRetentionFloor` and the three `RemoteError` variants are
new variants on `#[non_exhaustive]` enums; what changes for a caller is which
errors produce them, and H1 and H3 are those. `Edge<R, A = Accept>`,
`StoreSyncPeer<S, I, A = Accept>`, `StepError<P, R, I, A = Infallible>`,
`StepFailure<P, S, A = Accept>`, `StorePeerError<R, W, A = Infallible>` and
`ServeError<R, W, A = Infallible>` default their new parameter, and `Edge::new`
and `StoreSyncPeer::new` still return the `Accept` form, so inference is
unchanged. `Infallible: Classify` is a new impl no downstream crate could have
written. `Fixture::REMOVAL` and `remove_outside_port`, and `SyncFixture::REOPEN`,
`COMPACTION`, `reopen` and `compact_recorded_before`, have defaults, so a
fixture compiles unchanged; H4 – H6 are what they fail. `Removed`,
`WithholdingStore`, `WithholdError`, `RetentionGap`, `Accept`, `Adjudicate`,
`SendAdjudicate` and `serve_sync_adjudicated` are new items.
`directional_merge_rules_compose` (#441) and the SY-7 and SY-10 rules' move onto
the shipped hook (#450) change no rule's verdict. The seven clauses ADR-0108
froze bind from `1.0.0`; freezing one changes no behaviour. Cloudflare's HTTP
mapping carries `Reseed` as 400, which reads back as `Stop`: safe, and not yet
reported as a gap.

**Pending:** none.

## [0.6.0] — 2026-11-09

Replication runs over the network. Phase 13 built `happenstance-sync`'s
runner, `runner::Edge`, which drives one edge a step at a time or through a
caller-owned backoff loop, acts on each failure class, keeps its watermark
through the projection port, and stops when the far side answers as a new
store incarnation. It built the network peer's two halves, `StoreSyncPeer`,
`serve_sync` and `RemoteSyncPeer`, and three real peers that pass the peer
suite: `happenstance-neon`'s `NeonSyncPeer`, `happenstance-cloudflare`'s
Durable Object served over HTTP, and a `StoreSyncPeer` over
`happenstance-postgres`. Every adapter reads its log back in write groups
(ADR-0105), so a push carries the writes the log was made of. Nineteen more
clauses are `[FROZEN]` (ADR-0107), and ADR-0003, opaque payloads, is no longer
provisional (ADR-0106).

**This is a breaking release from `0.5.x`.** If you replicate, **every peer in
a deployment upgrades together**: the wire format is version 3, a version-2
buffer is refused, and `Pulled` and `Ack` carry a `responder` whose JSON key is
required (ADR-0104). **Every event store's schema moves**, for write groups:
`happenstance-postgres` and `happenstance-neon` **migrate, then deploy** (apply
migration 3 to every schema before this build writes to it, or its first
append fails); `happenstance-sqlite` migrates a file to schema version 2 when
this build opens it, after which an older build refuses the file, so stop
every older process before the first open; `happenstance-cloudflare` adds two
columns in `migrate` and an older build keeps working. On Postgres and Neon an
append against a schema whose identity row is gone now refuses with
`MissingIdentity`. An adapter author takes new rules in both testkits, and a
projection fixture must state its new `REOPEN` capability. `happenstance` and
`happenstance-core` do not change: an application on the in-memory store, with
no `sync` feature, changes nothing. The
[`0.6.0` trace](#060-trace) at the end of this section lists every break with
the decision behind it, and [`docs/upgrading-to-0-6.md`](docs/upgrading-to-0-6.md)
walks them. All nine crates move to `0.6.0` together.

### Added

- `happenstance-sync-testkit`: the ingest rule
  `bulk_ingest_is_idempotent_in_bounded_round_trips` (SY-14, VT-24, #139).
  One call of VT-24's floor, 128 foreign events in seven groups, after a
  first call delivered every third of them and the last: it must land
  counted 84 appended and 44 skipped, with each event held once and every
  earlier row kept, and the same call again is 128 skips that change
  nothing. A capacity refusal of that call is reported under VT-24, whose
  body now says so: on the ingest path the batch is the call, as VT-36 already
  says of tags, and a push of 128 events is what `PeerLimits::minimum`
  declares a peer takes.
  Two new wrong stores fail it and nothing else: one that looks up the
  first 64 identities of a call only, and one that caps a call at 64. Every
  mounted ingest family runs it, so an adapter whose ingest refuses a
  128-event call now fails (behaviour; CF-32). The live Neon measurement below
  is recorded in ADR-0107, which freezes SY-14.
- `happenstance-neon`: SY-14's bound counted on the peer it was deferred for
  (#139). `rotors_ingest_is_one_request_per_push_however_much_is_held` pushes
  Kestrel Rotor's 1,840 events, 46 write groups of 40, through
  `NeonSyncPeer` over the scripted transport: 16 pushes at the minimum
  peer's 128 events, 16 requests, each the same five statements, and the
  replay 16 again. `rotors_bulk_ingest_through_the_live_neon_peer_is_bounded`
  is its `#[ignore]`d live twin, which `live-neon`'s library trio runs. It
  seeds every third event first, asserts the counts and that each push
  averages under one event's share of the 34-minute window, and prints `SY14-MEASURE` lines. Tests only; no API change.
- `happenstance-sync`: `runner::Watermark` and `runner::LoadWatermarkError`,
  and `Edge::watermark` and `Edge::restored` (#143, SY-31). The runner half of
  SY-31: an edge's confirmation watermark, its far side's identity and
  `SyncStatus::confirmed`, is kept through `ProjectionStore` under
  `ProjectionId::sync_watermark`, never as an event. `Watermark::commit` takes
  the caller's batch, so whatever read model the caller wrote into it through
  its adapter's own API lands in the same commit, or neither does; PS-9 gives
  the port no write vocabulary, so the runner writes no rows of its own.
  `Watermark::load` reads it back, answering `None` for a peer never synced
  and `LoadWatermarkError::NotLive` for a rebuilding checkpoint under the id,
  which `commit` never writes, and `Edge::restored` resumes an edge from it.
  `Edge::watermark` is `None` until the far side has named its store and
  acknowledged a push. The pull token is not kept: an edge restored without it
  pulls from the start, and ingest skips what it holds. Additive.
- `happenstance-sync-testkit`: the watermark family (#143), one rule,
  `watermark_rules::watermark_advances_transactionally_with_a_read_model`
  (SY-31), over a `happenstance_testkit::ProjectionFixture`, called directly
  as the convergence family's are. It plays the shipped runner: a real `Edge`
  to an in-memory far side, its `Watermark` committed with a probe row, read
  back through a fresh handle, an edge restored from it pushing nothing, a
  second peer's watermark kept apart, and a stale one refused as
  `CommitError::CheckpointRegression` with its row left out. It detects a
  projection store that refuses the reserved `sync/` prefix, one that keeps a
  watermark in its handle rather than its store, one that keys every peer's
  watermark alike, and one that upserts it beside the batch around the port's
  regression check: each is in `tests/wrong_watermark_stores.rs` with the
  message it fails on, beside a faithful wrapper that passes. Mounted against
  `MemoryProjectionFixture`, `happenstance-sqlite`'s projection fixture, both
  of `happenstance-postgres`'s (`live-postgres`) and `happenstance-neon`'s
  (`live-neon`), in test targets those jobs already run.
- `happenstance-testkit`: `append_reports_exceeded_store_limits` gains CF-40's
  budget-unit branch (#143). Where a fixture states both `MAX_EVENT_DATA_LEN`
  and `MAX_METADATA_LEN`, one event at both ceilings at once must be accepted,
  because each byte ceiling bounds its own field: `data` plus metadata,
  `ReplicatedEvent::payload_len`, is the replication port's unit, never a
  store's, and SY-18 holds a peer's one budget to both field ceilings. It
  detects `SharedPayloadBudgetStore`, which states both and holds their sum to
  the payload's ceiling, so each field at its ceiling alone fits and no other
  branch saw it. Every store in the workspace that states both,
  `happenstance-cloudflare` (ADR-0093's carving fits one row at all four) and
  `GappedPositionFixture`, already accepts it.
- `harness/sync-round-trip` and `harness/workerd`: the runner's push through
  the two unlike real peers keeps the local log's write groups (#143, SY-30).
  The shipped `Edge` pushes a SQLite log of appends of 2, 3 and 1 events and a
  guarded ingested group of 2 through a peer declaring 4 events a batch, so it
  takes several pushes, and the far side's pull hands back the four writes
  whole, the ingested one with its guard. Run against `NeonSyncPeer`
  (`live-neon`), the Postgres `StoreSyncPeer` (`live-postgres`) and the
  Durable Object over HTTP (`workerd`, local and deployed), each picked up by
  the job's existing strict list/run/assert; a gate test shows the pre-#420
  push, cut at the batch limit, failing the same check on the same log.
- `happenstance-neon`: `NeonSyncPeer` and `NeonPeerError`, behind `sync`
  (#131). A `SyncPeer` whose far side is a Neon store reached over its HTTP
  endpoint, in **one SQL request per pull and one per push**: a pull is the
  write-group read and the identity read in one read-only `REPEATABLE READ`
  batch, so `waiting` (SY-37) and the responder (ADR-0104) come from the
  page's own snapshot; a push is the ingest's statements, the watermark and
  the identity in one `REPEATABLE READ` batch, so the ack confirms what that
  transaction wrote. The alternative that lost is `StoreSyncPeer` over
  `NeonEventStore`, which works and meets SY-37 but costs two HTTP round trips
  a pull and three a push. The token is `StoreResume`, pages are whole write
  groups, a push writes no compensation, and `new` declares
  `PeerLimits::minimum`. Its own error type because `StorePeerError`'s limit
  variants cannot be built outside `happenstance-sync`; the classes match
  (SY-36). `NeonError` gains `ResultSets { expected, actual }`, class `Stop`,
  for a batch answered with a different number of result sets than it sent
  statements. `sync_peer_conformance!`, a replay, and a byte-identical round trip
  against an in-memory near store are mounted in the library target, which
  `live-neon` already runs. No new SQL: the store's group read, ingest,
  watermark and identity statements, shared with its ports.
- `happenstance-postgres`: the Postgres sync peer is
  `StoreSyncPeer<PostgresEventStore, PostgresEventStore>`, with no type of its
  own (#131): over a pool the extra queries are cheap and `read_groups`
  already decides `waiting` in its statement. `sync_peer_conformance!`, a
  replay and a byte-identical round trip are mounted in the library target,
  which `live-postgres` already runs.
- `harness/sync-round-trip` (`happenstance-sync-round-trip-harness`), an
  unpublished instrument crate (#131): a native SQLite store through
  `NeonSyncPeer` and through `StoreSyncPeer` over Postgres, payload bytes
  identical both ways, and a replayed batch that changes nothing. A crate of
  its own because the round trip needs two adapters in one build and no
  adapter depends on another; `harness/workerd` is the precedent (#130).
  `live-neon` runs its `neon::` cases and `live-postgres` its `postgres::`
  cases, each as a strict list/run/assert trio.
- `happenstance-sync-testkit`: the restore family (#133), VT-6's restore
  half. `restore_rules::restored_peer_does_not_reissue_identities` writes an
  event, takes a backup, writes a second, restores the backup and runs the
  adapter's documented post-restore procedure, writes a third, and fails a
  peer that hands back one `EventId` for two different events: the defect
  VT-6's `Rejects:` line names, a store whose identity survives a restore and
  so gives a new event the identity a lost one was issued, which every peer
  that pulled the lost one then dedupes away. It also fails a restore that
  restores nothing and a store that stamps its current incarnation on what it
  reads back, so a re-mint rewrites restored history; no position is compared.
  Mounted with `restore_conformance!` over a new `RestoreFixture` trait
  (`connect`, `append_local`, `back_up`, `restore`), with
  `emit_restore_tokio!`, `emit_restore_blocking!` and
  `for_each_restore_rule!`. A family of its own rather than a capability on
  `SyncFixture`, because `MemorySyncPeer` issues no identity to reissue and
  every peer-family mutant is built on it. `MemoryRestoreFixture` is the
  reference: a `StoreSyncPeer` over `MemoryIngestStore`, restored by ingesting
  the backed-up groups into a fresh incarnation. `tests/wrong_restores.rs`
  pins each wrong peer to its exact failing set.
- `happenstance-postgres`: the restore family is mounted on the Postgres
  sync peer (#133), in the library target `live-postgres` already runs. A
  restore is simulated in place (rows deleted, `event_position_seq` set back,
  the identity row put back) and followed by `remint_identity`, the procedure
  ADR-0086 documents; the same sequence with the re-mint skipped is the
  negative control, and reissues the identity the lost event was given.
- `happenstance-sync-testkit`: the convergence family (#141), and with it a
  dependency on `happenstance`, the typed layer, with its `postcard` codec.
  `convergence_rules::convergent_projection_is_interleaving_independent`
  (SY-20) runs a projection declared `happenstance::ConvergentProjection`
  under two interleavings of one set of events from two origins — origin
  one's first, then origin two's — and fails it when the two read models are
  not byte-identical. The defect it detects is a declared fold whose answer
  depends on arrival order: `unit-ledger`, which keeps whatever arrived last
  per serial, a first-arrival-wins fold, an arrival rank kept as an order,
  and FIFO cost layers declared convergent, each failed in
  `tests/wrong_projections.rs` beside a control ordered by `EventId`. It also
  refuses, rather than passes, a case with one origin empty and a run that
  applied fewer events than it was handed, because either makes the two
  interleavings one log.
  `convergence_rules::non_convergent_projections_are_excluded_not_failed`
  (SY-22) is the cost-layers test: FIFO cost layers, which does not declare
  convergence, must commit two read models under those interleavings where
  stock-on-hand over the same events commits one, and handing it to the
  SY-20 rule is a `compile_fail` fence beside a compiling control. The defect
  it detects is a convergence check with no exclusion, which fails an honest
  projection, and a check that replays one interleaving twice, which passes
  every projection. A projection author writes a `ConvergenceFixture` (the
  projection, its store, the two origins' events, and its read model as
  bytes); `StockOnHandFixture` and `CostLayersFixture` are the reference
  cases. ADR-0107 freezes SY-20 and SY-22 on these rules.
- `happenstance-sync`: the `runner` module, the first half of the runner
  (#244). `runner::Edge` drives one edge — a local store that is both
  `EventStore` and `IngestStore`, against one `SyncPeer` — one caller-driven
  `step` at a time: pull and ingest, then push the local log above the
  confirmed watermark, as much as the peer's `limits()` admit. Nothing is
  spawned, and the bounds are the bare flavours, so a `!Send` Durable Object
  store and peer drive an edge unchanged; for `Send`-flavour ports with a
  `Send + Sync` resume token the step's future is `Send`, so it spawns.
  `Edge::status` returns a `SyncStatus` without a round trip: the confirmed
  local position, how many local events sit above it (`runner::Pending`,
  exact or a lower bound, because a step reads at most one batch plus one),
  what the last pull said is waiting, the far side's last acknowledged
  watermark, and the phase and class of the last failure. A `Stop`-class
  failure stops the edge, and later steps return `StepError::Stopped` without
  I/O. A refused push leaves the local log as it was (SY-34).
  `Edge::resuming` takes back a watermark and a resume token a caller kept,
  since where they are stored is SY-31's; one edge belongs to one peer for
  its whole life. A push carries the local log in the writes it was made of
  (SY-30, SY-39, #420): one group per local append, one per ingested group
  with its guard and compensation, never a group split across two pushes; a
  first group larger than the peer's limits is offered alone, so the peer's
  refusal states its class. The confirmed watermark is the first position of
  the last group acknowledged. The local store is bound on `IngestStore` and
  `WriteGroupStore`, not `EventStore`.
  The next entry is the runner's second half.
- `happenstance-sync`: the runner's second half (#244). **The incarnation
  check** (ADR-0104): an edge pins the far side's store from the first
  `Pulled::responder` or `Ack::responder` whose answer took effect, and an
  answer naming another store stops the edge before it is acted on — a pulled
  batch is not ingested, an ack does not move the watermark — and leaves the
  local log alone (SY-34). The step returns `runner::StepError::Incarnation`
  and the status reads `EdgeState::Stopped(StopCause::Incarnation(_))`; both
  carry a `runner::IncarnationChanged` naming the phase, the store the edge
  knew and the one that answered. An answer naming no store is no evidence.
  `SyncStatus::responder` exposes the pin and `Edge::with_responder` restores
  it on a resumed edge. **The four classes** (SY-36): `Transient` changes
  nothing; a `Split` of a push of several write groups halves the events the
  edge offers per push, for the rest of its life; a `Split` of one group, or
  outside the push, and any `Park`, park the edge (`EdgeState::Parked`, and
  `StepError::Parked` on every later step, without I/O); `Stop` stops it.
  **A bounded outbound buffer**: a push carries at most `Edge::with_buffer`
  events (`Edge::DEFAULT_BUFFER`, 1,024), whatever the peer's `limits()`
  declare, so a step reads at most one more than that. **A caller-owned
  loop**: `Edge::run` steps until the edge is synced, quiet or halted, and
  waits out each transient failure through a `runner::Sleep` (with a
  `SendSleep` flavour) the caller supplies, paced by `runner::Backoff` —
  seeded, equal-jittered, exponential, capped, and spent after a number of
  attempts (`BackoffError` refuses a base above the cap). A spent backoff
  returns the error with the edge still running; a Durable Object reset is
  `Transient`, and stops the edge only through the incarnation check once it
  answers under a new `StoreId`. Nothing is spawned and no runtime is named.
  Changed before release, so no published version carried the earlier shape
  and nothing here breaks a `0.5.x` caller: `EdgeState::Stopped` and
  `StepError::Stopped` carry a `StopCause` rather than a `Failure`, and a
  single-group `Split` now parks the edge where it left it running.
- `happenstance-sync`: a network peer's transport-free halves (#117), with no
  feature and on wasm32. `StoreSyncPeer` is a `SyncPeer` over a store the
  caller holds — pull reads it above a `StoreResume` token (the store's own
  position), within the declared `PeerLimits`, and says `Waiting::Nothing` only
  when the read reached the end of the log; push ingests each group atomically
  through `IngestStore`. `serve_sync` answers a postcard envelope, given the
  `wire::Route` it arrived on, through a `StoreSyncPeer`. `Exchange` (and its
  `Send` flavour `SendExchange`) is the one-method transport, and
  `RemoteSyncPeer` the client peer over it, whose resume token is the wire's
  `ResumeToken`. Every new error states its class (SY-36): a version mismatch or
  undecodable bytes is `wire::CodecError`, `Stop`; a token no store peer minted
  is `ForeignToken`, `Stop`; a transport failure keeps the `Exchange` error's
  own class. `postcard` becomes a normal dependency of the crate. A pull hands
  its page back in the store's write groups (#420), each with the guard it was
  ingested under, and never cuts one; the token names the first position of
  the last group served. A head group larger than the page budget stalls the
  pull on one token, the rule an oversized event already had. The store is
  bound on `WriteGroupStore`, and a push stores each group's guard with it.
  `StoreSyncPeer` ingests
  with no compensation, so it cannot be SY-7's adjudicator; that hook is
  planned with SY-7 (#450, after #136). Both peers pass
  `sync_peer_conformance!`, and `StoreSyncPeer` the model family too.
- `happenstance-postgres` and `happenstance-neon`: a re-mint for after a
  restore or a copy (#104, ADR-0086, VT-6). `PostgresEventStore::remint_identity`
  and `NeonEventStore::remint_identity` replace the store's persisted
  `StoreId` with a freshly minted one and return it, refusing with
  `MissingIdentity`, and creating nothing, on a schema migration 1 never ran
  on. `happenstance_neon::migration::remint_statement` is the same statement
  as text, for the tooling that makes Neon branches. Run it after a
  `pg_restore`, a point-in-time recovery, or on every Neon branch that is
  created, reset or restored, with every writer stopped: the crate roots and
  READMEs carry the procedure. Events already written keep their identity.
  No schema change and no new migration: the re-mint updates the row
  migration 1 already writes.
- `happenstance-testkit`: a projection conformance rule,
  `committed_rows_and_checkpoint_survive_a_reopen` (PS-1, CF-17, #422). It
  commits a read-model row and a checkpoint through the port, drops every
  handle, reopens the fixture's storage and reads both back. It fails a
  projection store that keeps its committed state in process memory — an
  in-memory database shared behind one handle, or a write-back cache never
  flushed — and one whose checkpoint is durable while its read model is a
  process-local cache, which comes back claiming rows it no longer has. Every
  other projection rule reads back through a handle onto the same live
  process, so both passed the suite until now.
- **Breaking (CF-32): `happenstance-testkit`: `ProjectionFixture::REOPEN` and
  `ProjectionFixture::reopen`, the capability that rule is gated on, with the
  `Reopened` answer `reopen` returns and `UNSTATED_PROJECTION_REOPEN`, the
  default declension.** A fixture that declines `REOPEN` gets the rule as a
  reported skip carrying its own reason. **This can turn a passing adapter's CI
  red without a code change in the adapter**: the suite's
  `every_declined_capability_is_stated_by_this_fixture` now also fails a
  fixture that inherits `REOPEN`'s default reason, so a projection fixture
  written against `0.5.1` states `REOPEN` — declined with its own reason, or
  supported with an override of `reopen` that answers `Reopened::Discarded`.
- `happenstance-sync`: write groups (#420, SY-39, ADR-0105, accepted 2026-11-09). The
  `write_group` module's `WriteGroupStore` (and its `Send` flavour
  `SendWriteGroupStore`) reads a store's log back in the writes that made it:
  `read_groups(after, max_events)` returns whole `WriteGroup`s above `after`,
  each named by the lowest position it wrote and carrying the guard an
  ingested group arrived under, at most `max_events` events of them except
  that a first group is whole however large, and `Waiting::Nothing` only when
  the read reached the end. A group's name is the cursor. `GroupPageBuilder`
  is the paging every adapter shares, and checks the order it is fed rather
  than trusting it: a row naming a group at or below one already passed stops
  the builder, and its `finish` returns `GroupOrderError` (class `Stop`)
  instead of a page with a group torn in two. `encode_guard` and
  `decode_guard` are the stored form of a guard, one format byte and postcard.
  `IngestGroup` gains a `guard` field and `with_guard`, so an ingest records
  the guard a group arrived under. `MemoryIngestStore` implements the trait,
  with `GroupOrderError` as its error; it is additive, and the ingest port is
  unchanged.
- `happenstance-sqlite`: `SqliteEventStore` implements `WriteGroupStore`
  behind `sync`, over migration 2's columns, and stores an ingested group's
  guard. `SqliteEventStoreError::StoredGuard`, behind `sync`, is a guard the
  codec cannot write or read back, and `SqliteEventStoreError::GroupOrder`,
  behind `sync`, a stored `write_group` naming a group the read had already
  passed, which only a damaged file holds; both are classed `Stop`.
- `happenstance-postgres`: `PostgresEventStore` implements
  `SendWriteGroupStore` behind `sync`, over migration 3's columns, in one
  statement that orders rows by group so writers whose positions interleave
  still read back whole; an ingested group's guard is stored on its first row.
  `PostgresEventStoreError::StoredGuard` and `PostgresEventStoreError::GroupOrder`,
  both behind `sync` and classed `Stop`. Additive: the enum is
  `#[non_exhaustive]`.
- `happenstance-neon`: `NeonEventStore` implements the bare `WriteGroupStore`
  behind `sync`, in one read-only round trip, and stores an ingested group's
  guard. `NeonError::StoredGuard` (a stored guard that does not decode),
  `NeonError::UnstorableGuard` (one that does not encode, refused before the
  request is sent) and `NeonError::GroupOrder`, all behind `sync` and classed
  `Stop`; additive.
- `happenstance-cloudflare`: `CloudflareIngestStore` implements
  `WriteGroupStore` behind `sync`, the bare flavour, over the two columns
  `migrate` now adds, and stores an ingested group's guard on the group's
  first landed row. `CloudflareEventStoreError::StoredGuard` and
  `CloudflareEventStoreError::GroupOrder`, both behind `sync` and classed
  `Stop`, are SQLite's two (additive; the enum is `#[non_exhaustive]`). The
  write-group family runs on the Node shim in the gate and, through
  `harness/workerd`'s `/write-group-rule/<name>`, under local `workerd` warm
  and cold and on a deployed object.
- `happenstance-sync-testkit`: SY-30's rule, `push_envelope_preserves_group_boundaries`,
  in the peer family. It pushes three groups in one batch, two events under
  one guard, one event with no guard, and two events under a second guard, and
  pulls them back expecting the same three: it fails a peer
  that serves a page as one group, merging writes a store kept apart, and one
  that drops the guard a group was pushed with, so a relay forwards it
  without the evidence SY-6 makes travel.
- `happenstance-sync-testkit`: the write-group family (SY-39),
  `write_group_store_conformance!`, mounted on an `IngestFixture` whose store
  also implements `WriteGroupStore`, with its six rules:
  `an_append_reads_back_as_one_group`, which fails a store that records no
  groups or merges adjacent appends; `an_ingested_group_keeps_its_boundary_and_guard`,
  which fails one that drops an ingested guard or merges one call's groups;
  `compensation_joins_its_group`, which fails one that records a compensation
  as a group of its own, which a relay would forward apart from its losing
  event (SY-2); `a_group_after_a_redelivery_is_named_by_its_first_landed_row`,
  which fails one that names a group by the first position it allocated
  rather than the first row it wrote, which a sequence that burns a value per
  skipped re-delivery makes a position no row of the group holds;
  `a_read_never_cuts_a_group`, which fails a page filled by
  event, a first group skipped for being larger than the page, and a resume
  above a row position; and `pages_chain_on_first_and_end_with_nothing`, which
  fails a page its budget cut that says nothing is waiting. Each is pinned
  against its wrong stores in `tests/wrong_write_group_stores.rs`.
  `MemoryIngestFixture`, `happenstance-sqlite`, `happenstance-postgres`,
  `happenstance-neon` and `happenstance-cloudflare` mount it;
  `emit_write_group_wasm!` is the Durable Object's emitter, the twin of
  `emit_ingest_wasm!`.
- `happenstance-sync-testkit`: a sync conformance rule,
  **`round_trip_preserves_the_whole_log`** (SY-28, SY-27, #140). The defect it
  detects is a peer that replicates a slice: it stores and acknowledges every
  push, and withholds from its counterpart the events a type or tag filter
  matches, by tag, by type, or both (a filter on something the rule's log never
  carries passes) — the scoped hub, or the filtered spoke, that ADR-0027
  kept off the 1.0 port. Every other sync rule passed such a peer. The rule
  pushes a log spanning origins, types, regions, an untagged event and
  metadata, pulls it back to an empty batch, and holds every `EventId` to its
  push byte for byte, comparing no position. A new rule is a minor of this
  crate, and it can turn a passing peer adapter's CI red.
- `happenstance-sync-testkit`: an ingest rule of VT-9's own,
  `ingest_preserves_the_recorded_time` (#134). After one local append, it
  ingests two groups whose events were recorded before 1970, off a whole
  second, earlier than the event their origin numbered before them, and in
  2200, and
  requires each held event to carry exactly the `RecordedAt` its origin sent.
  It compares a held time with the sent one and nothing else: never two held
  times, never a time with a position, never the harness's clock. It fails a
  store that restamps an ingested event with its arrival time, one that keeps
  whole seconds, one that holds a time before 1970 as the epoch, one that
  holds recorded times non-decreasing with position, one that binds one
  time per group, and one that clamps a future time to its own clock;
  `tests/wrong_ingest_stores.rs` carries all six, each
  failing this rule alone. `ingest_preserves_origin_identity` no longer
  compares the recorded time, which was VT-9's half of it, so the restamping
  store fails VT-9's rule rather than VT-5's. Every adapter that mounts
  `ingest_store_conformance!` runs it with no edit. **This can turn a passing
  ingest adapter's CI red** without a code change in the adapter, as any new
  rule can.

- `happenstance-sync-testkit`: two rules (#136). `only_the_adjudicator_compensates`
  (SY-7) joins the ingest family: two stores take one conflicting pair in
  opposite orders, the rule plays the runner and holds a one-adjudicator
  assignment, and the adjudicator's log must hold one reversal filed under its
  own identity and the other store's none. It fails a store that mints a
  compensation under an incarnation it never read. It opens **two** stores, so
  **this can turn a passing adapter's CI red without a code change in the
  adapter**: an `IngestFixture` must give every store it opens a fresh
  incarnation, and the rule fails one that hands it the same store twice.
  `event_id_order_is_identical_on_every_peer` (SY-23) joins the peer family:
  events from three origins, numbered with gaps and arriving out of `EventId`
  order, must come back from the peer in the same `EventId` order, byte for
  byte, as their origins wrote them. It fails a peer that dedupes by the highest
  origin position it has seen from each origin. SY-7's falsification test runs
  beside the rule with two adjudicator configurations and records the
  divergence ADR-0027 predicted: after two adjudicators meet, their logs hold
  the same events, two reversals with two identities for one conflict,
  reversing opposite claims. No runner in `happenstance-sync` authors a
  compensation yet, so the rule cannot be handed one; the configuration SY-7
  forbids is that test's, not a mount's.
- `happenstance-sync-testkit`: `directional_merge_rules_compose` (SY-10, #137)
  joins the ingest family. It walks one edge as hub and spoke and one as peer
  to peer, two stores each, and plays a runner that holds a merge rule per
  direction. The hub adjudicates what the spoke pushes. The spoke takes what
  the hub sends unjudged, after the hub has refused its push once, and keeps
  its own claim. Both peers of the symmetric edge take each other's claim
  unjudged. Every count must be what the runner handed the store, and both
  logs must end holding the same facts. It fails a **store with the merge rule
  built in**: one that answers a group whose travelling guard its log breaks
  with a reversal of its own, and so, as a spoke, judges what the hub sends.
  Like SY-7's rule it opens two stores per walk, so **this can turn a passing
  adapter's CI red without a code change in the adapter**: a store that
  evaluates the guard it is sent, or a fixture that hands one store out twice,
  fails it. SY-10's falsification test runs beside it: with the hub's rule run
  on the spoke too, the spoke reverses the claim that reached the hub first,
  the hub reverses the spoke's, and once the logs meet no claim to the seat
  stands. `happenstance-sync`'s runner tests drive the shipped `Edge` over both
  topologies: its pull never compensates, and a hub's push handler
  adjudicates. The crate documentation now describes both topologies by the
  merge rule each direction takes.
- `happenstance-sync`: `SendPeer`, the `Send` flavour of the network peer's
  two halves (#421). `StoreSyncPeer` and `RemoteSyncPeer` implement only the
  bare `SyncPeer`, so a `!Send` store or transport stays a valid half, and
  coherence refuses them a `SendSyncPeer` impl beside it (RS-20-4).
  `SendPeer::new(peer)` wraps either one and implements `SendSyncPeer` (and so
  `SyncPeer`) by delegation: `SendPeer<StoreSyncPeer<S, I>>` for
  `S: SendWriteGroupStore + Sync` and `I: SendIngestStore + Sync`, and
  `SendPeer<RemoteSyncPeer<X>>` for `X: SendExchange + Sync`. Code generic over
  `SendSyncPeer` — `runner::Edge::step` or `Edge::run` inside `tokio::spawn` —
  now takes them. It is not a wrapper for any peer: a bare peer's futures
  promise nothing about `Send`, so the impl is written per peer. Additive; the
  two peers' own types and impls are unchanged.

- `happenstance-cloudflare`: the Durable Object as a sync peer over HTTP
  (#130), the `sync_http` module behind `sync` (additive).
  `serve_sync_request` answers one `POST` on `/sync/pull` or `/sync/push`
  through a `CloudflareSyncPeer`, a `StoreSyncPeer` whose two halves are the
  object's `CloudflareIngestStore`, by handing the body to
  `happenstance_sync::serve_sync`. A method other than `POST` answers 405; a
  body over `max_request_bytes` (the peer's `max_batch_bytes` plus a 1 MiB
  `ENVELOPE_ALLOWANCE`) answers 413 on its declared length or as soon as the
  bytes read pass the cap, so it is never buffered whole; a refusal answers
  the status its class maps to. `status_for` and `class_for` are the one
  table both ends read (`Transient` 503, `Split` 413, `Park` 422, `Stop`
  400; any other 5xx, 408 and 429 read back as `Transient`, and every other
  status as `Stop`), and `sync_route` names the two paths. A client behind
  Cloudflare's edge reads the platform's own pages (a 404 "There is nothing
  here yet", say) as `Transient` before it consults the table, as
  `class_for`'s documentation says. A refusal's body is the store's whole
  error chain, so a public mount belongs behind authentication. The sync family
  runs against it on the Node shim in the gate, through real
  `worker::Request`s, and under local `workerd` and on a deployed object in
  the `workerd` job (`harness/workerd`'s `/sync-peer-rule/<name>`), where
  every rule must answer `ran`. A native SQLite store replicates through
  the harness object over real HTTP in the same job, against `wrangler dev`
  and against the deployed Worker: payload bytes come back byte-identical in
  both directions, a batch replayed at the object or into SQLite changes
  nothing, and an object reset to nothing answers under a new identity,
  which stops the runner's edge before it acts on the answer and leaves the
  local log alone.

### Changed

- **`happenstance-sqlite` moves to `rusqlite` 0.41**, was 0.40, which bundles
  `libsqlite3-sys` 0.39 and SQLite 3.54. 0.40's bundled SQLite is affected by
  [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459): a
  database file opened with a crafted `-wal` of a different page size can make
  queries return uninitialised page-cache memory. `rusqlite` is re-exported and
  on the crate's public signatures, so a consumer that names `rusqlite` itself
  moves to `0.41` with it (H12). No code in the adapter changed.

- **Nineteen specification clauses are `[FROZEN]`** (#124, #128,
  [ADR-0107](.kb/decisions/0107-phase-13s-clauses-are-frozen.md), accepted
  2026-11-09). No code changed. VT-6 (a restore never
  reissues an `EventId`), VT-9 (ingest keeps the recorded time), VT-21 and
  VT-24 (the payload and batch floors, the ingest call being the batch), SY-14
  (bulk ingest in one round trip a pulled batch, measured on live Neon: Kestrel
  Rotor's 1,840 events in 16 one-request pushes, 1,583 ms), SY-18 (a peer
  declares its limits before the push), SY-20 and SY-22 (convergence, and the
  exclusion of a non-convergent projection), SY-23 (`EventId` order), SY-27 and
  SY-28 (whole-log replication and its round-trip rule), SY-30 (the push keeps
  write groups), SY-31 (the watermark goes through `ProjectionStore`) and CF-40
  (a store's byte ceilings are per field; data plus metadata is the replication
  port's unit). From `1.0.0`, loosening any of them is a major release. SY-7 and
  SY-10 stay `[PROVISIONAL]` until the runner has an adjudication hook; SY-29,
  SY-32 and WF-1 are renewed against their named experiments, so SY-32 is the only
  `[DEFERRED]` SY clause left. VT-36 is rescheduled to phase 14. SY-35's rule line
  no longer claims the convergence family (#431). Four more are frozen on the
  owner's separate yes for each (ADR-0107 §5): SY-36 (every peer error states its
  class), SY-37 (a pull says whether anything is waiting), SY-38 (an unheld own
  identity stops ingest) and CF-42 (a fixture that declines read-your-writes
  settles the frontier). SY-39 (a store reads its log back in write groups)
  freezes with ADR-0105, accepted the same day.
- ADR-0003 (opaque payloads) is no longer provisional (#126). ADR-0106,
  accepted 2026-11-09, lifts the marker on three byte-identical SQLite round
  trips through unlike peers: the Durable Object under workerd, `NeonSyncPeer`
  on a live endpoint, and the Postgres peer. No code changes.

- **Breaking (behaviour): `happenstance-postgres`: a handle no longer caches
  the store's identity** (#104). Every append, and every ingest, reads `store_meta` inside its own
  transaction, so a re-mint is seen by the next append on every handle and
  clone, with no restart; it costs one primary-key read per append. An append
  or an ingest on a schema whose identity row is gone now refuses with
  `MissingIdentity`, where a handle that had read the row before went on
  stamping it.
- **Breaking (behaviour): `happenstance-neon`: an append on a schema whose
  identity row is gone inserts nothing and refuses with
  `NeonError::MissingIdentity`** (#104), where
  it used to commit rows with a NULL origin that every later read refused as
  `UnstampedEvent`. An ingest on such a schema now writes nothing and
  refuses with `IngestError::Store(NeonError::MissingIdentity)`, where its
  compensation used to commit with a NULL origin.
  `NeonError::MissingIdentity` is no longer behind `sync` (additive: the enum
  is `#[non_exhaustive]`).
- **`happenstance-sync`: every pull and push answer names its responder, and
  the wire format is version 3** (#244, ADR-0104). **Breaking.**
  `Pulled` and `Ack` gain a last field, `responder: Option<StoreId>`: the
  store incarnation that answered, so a runner can tell that a peer was
  restored or re-minted under a new `StoreId` (VT-6). `Pulled::new` and
  `Ack::default()` say `None`; `Pulled::with_responder` and
  `Ack::with_responder` say more. Code that builds either type through its
  constructor compiles unchanged; both were already `#[non_exhaustive]`.
  `StoreSyncPeer` stamps its store's `store_id()` on every answer, read on each
  call and never cached, which costs one more store read per pull and per push
  (on Neon, one more read-only round trip to the database; none on the sync
  wire). `StorePeerError` gains `Identity`, for an identity that could not be
  read, classed by the store's error. `serve_sync` and `RemoteSyncPeer` carry
  the field through the envelope. The field is a shape change, so
  `wire::FORMAT_VERSION` is now 3, and a version-2 buffer is refused as
  `WireError::UnsupportedFormatVersion`: **every peer in a deployment upgrades
  together**. The key is required: a JSON pulled or ack without `responder`
  is refused as a missing field, rather than read as naming none.
- **Breaking (schema): `happenstance-sqlite`: migration 2** (#420). `open`, `open_on` and
  `open_in_memory` add `write_group` and `group_guard` to `event` on a file
  whose marker reads 1, and raise the marker to 2 in the same transaction;
  `SCHEMA_VERSION` is `2`. Every row an append or an ingested group writes
  records the write's first position, so a runner and a store peer read the
  log back in whole writes. A row written
  before the migration reads as a group of its own; there is no backfill.
  **Upgrading:** a build before this one refuses a file this one has opened,
  with `UnsupportedSchemaVersion`, so deploy it to every process that opens a
  store before any of them opens it. The migration is two `ALTER TABLE … ADD
  COLUMN`s, which do not rewrite the table. `SqliteEventStore::new` never
  migrates, and now refuses a file still at 1 with the new
  `SqliteEventStoreError::SchemaNeedsMigration { found, required }` (class
  `Stop`; additive, the enum is `#[non_exhaustive]`), where it would otherwise
  wrap the file and fail its first append with `no such column`: a caller that
  wraps its own connection with `new` opens the file once through `open_on`
  first.
- **Breaking (schema): `happenstance-postgres`: migration 3** (#420), `migration::MIGRATION_3`
  (`migrations/0003_write_group.sql`): `write_group` and `group_guard` on
  `event`, both nullable, and the partial index `event_write_group_idx`.
  `migration::apply` now sends migrations 1 and 3 in one batch, and
  `SCHEMA_VERSION` is `2`. Every `INSERT` names `write_group`: an append
  binds its lowest position on every row; an ingested group's rows are stamped
  with the lowest position it landed, a re-delivered row's burnt position never
  naming a group, and its compensation joins it. A row written before the
  migration reads as a group of its own; there is no backfill. **Upgrading:
  migrate, then deploy.** Run `migration::apply` against every schema before
  deploying this build to any process that writes to it: this build fails its
  first append with an undefined-column error against a schema without
  migration 3. The `ALTER TABLE`s rewrite no row but take a brief exclusive
  lock; the index build blocks writes while it runs, and on a large table can
  be made first with `CREATE INDEX CONCURRENTLY` under the same name. An older
  build keeps working against a migrated schema, writing rows that read as
  groups of one.
- **Breaking (schema): `happenstance-neon`: migration 3** (#420), `migration::MIGRATION_3`, with the
  new `@write_group_idx@` placeholder `migration::render` fills: the same two
  columns and partial index as `happenstance-postgres`'s. An append computes
  its group inside its one `INSERT`; an ingest writes a provisional negative
  tag per group and replaces it with the lowest position the group landed in a
  third statement of the same request, so the request is now the write, the
  refusal and the stamp, and no tag outlives the commit. **Upgrading: migrate,
  then deploy**, as for `happenstance-postgres`: send
  `migration::request(MIGRATION_3, &config)` after migration 1 before this build
  writes to the schema.
- **Schema: `happenstance-cloudflare`: write groups** (#420). `migrate` asks `PRAGMA
  table_info` for the log's event table and adds `write_group INTEGER` and
  `group_guard BLOB` where they are missing, each on its own, per namespace;
  a second `migrate` adds nothing. The append's identity stamp now also names
  the batch's first position as its write group, and ingest's foreign stamp
  names the group's first landed row and puts the guard on it, so no row is
  written twice for it. A row written before the columns existed reads as a
  group of its own; there is no backfill. **Upgrading:** there is no schema
  marker, so a build before this one keeps opening an object this one has
  migrated, and the rows it writes read as groups of one. Deploy this build
  to every writer and peer of an object before it serves replication.

### `0.6.0` trace

Every break `0.6.0` carries, each with the decision that caused it, written on
2026-11-09 against `claude/p13-exit` at `48af8178` merged with `main`. It has
**hand** rows only. Each was found by reading every entry above for a changed
signature, a removed or renamed item, a changed value or a changed refusal, and
by diffing the nine crates' `src/` against `v0.5.1` for removed `pub` lines:
the only ones are the three constants H1, H3 and H4 change. `happenstance` and
`happenstance-core` have no change in `src/` beyond one doc comment.

**Not run here:** `cargo semver-checks` is not installed on the machine that
wrote this table. Before tagging, run `cargo semver-checks check-release
--workspace --baseline-version 0.5.1 --release-type minor` on `phase-13` →
`main`'s merge commit. Any lint it reports that no row below covers becomes a
**T** row.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| H1 | `happenstance-sync` | `wire::FORMAT_VERSION` is `3`, was `2`, and a version-2 buffer is refused as `WireError::UnsupportedFormatVersion`, so every peer in a deployment upgrades together (behaviour) | hand | [ADR-0104](.kb/decisions/0104-every-pull-and-ack-names-its-responder.md), [ADR-0097](.kb/decisions/0097-the-sync-message-set-and-a-version-on-every-message.md) | Changed |
| H2 | `happenstance-sync` | `Pulled` and `Ack` gain the field `responder: Option<StoreId>`; both were `#[non_exhaustive]`, so a constructor call compiles unchanged, but a JSON pulled or ack without the `responder` key is refused as a missing field (serialised shape) | hand | ADR-0104 | Changed |
| H3 | `happenstance-sqlite` | the event store's `SCHEMA_VERSION` is `2`, was `1`: `open`, `open_on` and `open_in_memory` migrate a file at 1, after which a build before this one refuses it with `UnsupportedSchemaVersion`, and `SqliteEventStore::new` refuses a file still at 1 with `SchemaNeedsMigration` (behaviour) | hand | [ADR-0105](.kb/decisions/0105-write-groups-are-recorded-per-row.md) (SY-39, #420) | Changed |
| H4 | `happenstance-postgres` | `SCHEMA_VERSION` is `2`, was `1`, and every `INSERT` names migration 3's `write_group`, so this build's first append against a schema without migration 3 fails with an undefined column: migrate, then deploy (behaviour) | hand | ADR-0105 (#420) | Changed |
| H5 | `happenstance-neon` | as H4, through `migration::MIGRATION_3` and the new `@write_group_idx@` placeholder `migration::render` fills: migrate, then deploy (behaviour) | hand | ADR-0105 (#420) | Changed |
| H6 | `happenstance-postgres` | a handle reads the identity row on every append and ingest instead of caching it, so a schema whose identity row is gone refuses with `MissingIdentity` where a warmed handle went on stamping (behaviour) | hand | [ADR-0086](.kb/decisions/0086-postgres-and-neon-keep-mint-once.md) (VT-6, #104) | Changed |
| H7 | `happenstance-neon` | an append or ingest on a schema whose identity row is gone refuses with `NeonError::MissingIdentity`, where it committed rows with a NULL origin (behaviour) | hand | ADR-0086 (VT-6, #104) | Changed |
| H8 | `happenstance-testkit` | a new projection rule, `committed_rows_and_checkpoint_survive_a_reopen` (PS-1, CF-17), gated on the new `ProjectionFixture::REOPEN`; `every_declined_capability_is_stated_by_this_fixture` now fails a projection fixture that inherits `REOPEN`'s default reason (behaviour; CF-32) | hand | #422 | Added |
| H9 | `happenstance-testkit` | `append_reports_exceeded_store_limits` gains CF-40's budget-unit branch, which a store stating both byte ceilings and holding their sum to one budget now fails (behaviour; CF-32) | hand | [ADR-0107](.kb/decisions/0107-phase-13s-clauses-are-frozen.md) (CF-40, #143) | Added |
| H10 | `happenstance-sync-testkit` | the ingest family gains `ingest_preserves_the_recorded_time` (VT-9), `bulk_ingest_is_idempotent_in_bounded_round_trips` (SY-14, a 128-event call), `only_the_adjudicator_compensates` (SY-7) and `directional_merge_rules_compose` (SY-10); the last two open two stores, so an `IngestFixture` that hands out one store twice now fails (behaviour; CF-32) | hand | ADR-0107, #134, #139, #136, #137 | Added |
| H11 | `happenstance-sync-testkit` | the peer family gains `round_trip_preserves_the_whole_log` (SY-28), `event_id_order_is_identical_on_every_peer` (SY-23) and `push_envelope_preserves_group_boundaries` (SY-30), which a peer that filters, reorders or merges what it serves now fails (behaviour; CF-32) | hand | ADR-0107, [ADR-0027](.kb/decisions/0027-whole-log-replication-and-the-merge-rule.md), #140, #136, #420 | Added |
| H12 | `happenstance-sqlite` | the re-exported `rusqlite` is `0.41`, was `0.40`, so a consumer that passes its own `rusqlite::Connection` to `open_on` or `new` moves its `rusqlite` requirement to `0.41` with it (API, through the re-export) | hand | [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459) | Changed |

**Schema, and not a break:** `happenstance-cloudflare`'s `migrate` adds
`write_group` and `group_guard` where they are missing, with no marker, and an
older build keeps working against a migrated object, writing rows that read as
groups of one (Changed).

**Not a break, recorded so the absence is a decision:** `EdgeState::Stopped`
and `StepError::Stopped` carrying a `StopCause` rather than a `Failure` changed
inside the runner before any release carried it: the whole `runner` module is
new in `0.6.0`. `IngestStore::store_id` became `async` and fallible in `0.4.4`,
under that release's entry, and does not change here. `IngestGroup` gains
`guard` on a `#[non_exhaustive]` struct. The new error variants
(`SqliteEventStoreError::SchemaNeedsMigration`, `StoredGuard` and `GroupOrder`
on the four adapters' errors, `NeonError::ResultSets` and
`NeonError::UnstorableGuard`) are on `#[non_exhaustive]` enums, and
`NeonError::MissingIdentity` leaving `sync` widens what builds.
`StoreSyncPeer`, `RemoteSyncPeer`, `serve_sync`, `SendPeer`, the
`write_group` module, `NeonSyncPeer`, the `sync_http` module and the restore,
convergence, watermark and write-group families are new items. The
`ProjectionFixture::REOPEN` constant and `reopen` method have defaults, so a
fixture compiles unchanged; H8 is what it fails.

**Pending:** none.

## [0.5.1] — 2026-11-08

Documentation and tooling only: no public API changes, and nothing a `0.5.0`
caller has to do. The rustdoc of two crates builds again, the testkit's under
its default features and neon's with `--no-default-features`, comments that
described features which no longer exist are corrected, and `cargo xtask ci`
gains a step so the testkit's case cannot come back unseen.

### Fixed

- `happenstance-neon` (documentation only): the crate root's rustdoc builds
  with `--no-default-features` again (#409). It linked the `event_store`
  module, which exists only behind `event-store`; the page now names it
  without linking it. docs.rs builds with every feature and was not affected.

- `happenstance-sqlite` (documentation only): the `projection_store` module's
  rustdoc no longer says the module is exempt from semver or that it forwards
  `happenstance-core`'s `unstable-projection`. Neither has been true since
  `0.3.0` (#398).
- `happenstance-neon` (documentation only): `NeonError::ForeignBatch`
  links `CommitError::ForeignBatch` and `ResetError::ForeignBatch` instead of
  explaining that they could not be linked behind a feature that no longer
  exists (#398).
- `happenstance-testkit` (documentation only): the crate's rustdoc builds
  under its default features again (#396). `Fixture::READ_YOUR_OWN_WRITES`
  linked the `model` module, which exists only behind `proptest`, so
  `RUSTDOCFLAGS="-D warnings" cargo doc -p happenstance-testkit` failed with
  an unresolved link. The page now names the module without linking it.
  docs.rs builds with every feature and was not affected.

## [0.5.0] — 2026-11-07

The typed projection runner leaves its gate. Phase 18 made `Projection::apply`
`async`, gave a projection an error of its own, named the runner's chunk, keyed
its checkpoint on the query it reads, and added skip-and-record, a fan-out
runner and the convergence declaration. This release removes `happenstance`'s
`unstable-projection` feature, so all of it is in every build and, from here,
covered by semver like the rest of the crate.

**This is a breaking release from `0.4.x`.** If you enabled
`unstable-projection`, six changes reach your code, each an entry below:
`apply` is `async` and is handed a `Delivered<E>`; `Projection` gains
`type Error`; `run_projection` takes a `Chunk`; the runner keys its checkpoint
on a derived id, so a checkpoint `0.4.x` wrote reads `NeverRun` unless you
adopt it; code generic over the projection that spawns its run implements
`SendProjection` and writes new bounds; and the feature itself is removed, so
a manifest that names it no longer resolves. A seventh, `on_error`, needs no
change. If you never enabled the feature, your application code does
not change. An adapter author also takes a new rule in each testkit, and
`happenstance-sqlite`'s projection schema moves to version 2. The
[`0.5.0` trace](#050-trace) at the end of this section lists every break with
the decision behind it, and [`docs/upgrading-to-0-5.md`](docs/upgrading-to-0-5.md)
walks them. All nine crates move to `0.5.0` together.

### Changed

- **Breaking, behind `unstable-projection`: `happenstance::Projection::apply` is
  `async` and is handed a `Delivered<Self::Event>`**
  ([ADR-0074](.kb/decisions/0074-projection-apply-is-async.md), #98, #135, #138).
  An implementation changes `fn apply(&mut self, event: E, batch: &mut B)` to
  `async fn apply(&mut self, event: Delivered<E>, batch: &mut B)` with the same
  return type, and reads the event with `event.into_event()` or `event.event()`.
  A projection over a buffered batch never awaits: its run is ready at the
  first poll and behaves as before. A projection over a live batch can now
  await a statement through it. Its error type changed too, in the next
  entry. `unstable-projection` makes no semver promise (ADR-0066).
- **Breaking, behind `unstable-projection`: a projection fails with its own
  error** (PS-28, ADR-0074 decision 8, #99). `Projection` gains
  `type Error: core::error::Error + From<<Self::Store as ProjectionStore>::Error> + 'static`,
  and `apply` returns `Result<(), Self::Error>`. A projection whose only
  failure is the store's migrates with one line,
  `type Error = <its store's error>;`, and `?` on a store call inside `apply`
  still compiles. `ProjectionError` gains a third type parameter `A`, the
  projection's error, which `Apply`'s `source` now carries, and there is no
  default: `ProjectionError<R, W>` no longer compiles. It also gains a
  `Policy` arm, for a failing `on_error` (below). A caller generic over `P` that
  sends the error elsewhere, into `anyhow` for instance, adds
  `P::Error: Send + Sync` to its own bounds.
- `happenstance` (behind `unstable-projection`): `run_projection` takes
  `chunk: Chunk` rather than a bare `NonZeroUsize` (ADR-0070, #120). Migrate
  with `Chunk::of(n)`. `Chunk` is `#[non_exhaustive]` and `Copy`, with a
  private representation and no `Default`; the runner stays exempt from semver
  while the feature gates it.
- **Behaviour change, behind `unstable-projection`: `run_projection` reads and
  commits a projection's checkpoint under `checkpoint_id(&projection)`**, not
  under `projection.id()` (PS-25, ADR-0074 decision 9, #107). The id is the
  name, `@`, and 16 lowercase hex digits of a 64-bit FNV-1a digest of the query
  the runner derives from the projection's event types and scope. A projection
  whose query changes now starts a new checkpoint and replays from the start,
  instead of resuming past events its old query never nominated.
  **A checkpoint written by `0.4.x` under the bare name reads `NeverRun` after
  the upgrade, so the projection rebuilds from the start.** To keep its
  position instead, adopt it — **only when the query did not change, and
  before the new runner first runs**: read the old checkpoint under
  `projection.id()`, and if it is `Live { through }` or
  `Rebuilding { through }`, `begin()` an empty batch and
  `commit(empty_batch, &checkpoint_id(&projection)?, through, authority)` with
  `Authority::Live` or `Authority::Rebuilding` to match. Adopting across a
  changed query re-creates the resume this change exists to prevent. The
  orphaned bare-name row is harmless, and `reset` clears it. A name longer than
  238 bytes is now refused with `ProjectionError::CheckpointId`, a new arm,
  because the name and its digest must fit VT-35's 255. Code that read a
  runner's checkpoint through `projection.id()` reads it through
  `checkpoint_id` now.
- **Breaking, behind `unstable-projection`: `Projection` gains a provided
  `on_error`** (PS-27, ADR-0074 decision 5, #101). No implementation has to
  change: the default answers `Policy::Halt`, and a run halts on a decode or
  apply failure exactly as before, with the same arm, position and checkpoint.
  `Progressed`, `#[non_exhaustive]`, gains `skipped`: the events `on_error`
  skipped and the run committed past, never counted in `applied`. Code generic
  over the projection that spawns the run adds `P::Error: Sync` beside
  `P::Error: Send`, because the runner holds the failure it hands `on_error`,
  which borrows the error, across that await.
- `happenstance-sqlite` (behind `projection-store`): the projection schema
  gains a `projection_protection` table, created on every open, and
  `projection_store::SCHEMA_VERSION` is `2` (PS-18, #118). A file is still
  written at marker 1 and stays there until its first protection raises it to
  2. So a build older than this one keeps opening files nothing has protected,
  and refuses a file with a protected projection with `UnsupportedSchemaVersion`
  rather than reset it blind. A handle that older build opened **before** the
  first protection is not stopped: deploy this build everywhere before
  protecting. A caller wrapping a connection with `SqliteProjectionStore::new`
  over a file last migrated before this release opens it once through `open`
  first, which adds the table.
- `happenstance-postgres` (documentation, no API change):
  `LivePostgresProjectionStore` is driven by `run_projection` since `apply`
  became `async`, and its crate docs and README no longer say it cannot be
  (#142). A projection awaits `LivePostgresBatch::execute` inside the live
  transaction, and the crate's live tests now run one against a server. The
  buffered `PostgresProjectionStore` stays the default: the live store holds a
  pooled connection for each chunk, and one statement the server refuses
  aborts its transaction unless `apply` rolls back to a savepoint it set (#103).
- **Eight specification clauses are `[FROZEN]`** (#127,
  [ADR-0102](.kb/decisions/0102-phase-18s-clauses-are-frozen.md)). No code
  changed. PS-16 (a reset clears the read model and the checkpoint together),
  PS-18 (a store can refuse a reset), PS-25 (a changed `Query` starts a new
  checkpoint), PS-27 (skip and record in one batch), PS-30 (a fan-out runner
  that catches a panic rolls back), PS-38 (a commit advances the checkpoint),
  SY-21 (a convergent projection is handed an `EventId`, never the arrival
  position) and CF-43 (what a fixture declaring `RESET_REFUSAL` promises). From
  `1.0.0`, loosening any of them is a major release. PS-25's freeze covers the
  derived id itself: the `@` separator, the item encoding and the FNV-1a digest
  `checkpoint_id` computes cannot change in 1.x, because a changed id orphans
  every stored checkpoint and rebuilds every view. PS-16's evidence is SQLite and `DELETE` only: no
  adapter here clears a view with `TRUNCATE`.

### Added

- `happenstance` (behind `unstable-projection`): `run_fan_out`, the fan-out
  runner, with `FanOut` and `ViewError` (#112, PS-30). It drives N views of one
  projection type from **one** read of the log, and each view ends with the
  rows, checkpoint and `Progressed` that `run_projection` alone would give it,
  under its own chunk window. A view whose decode, `apply`, `on_error`, `begin`
  or `commit` fails stops alone, with `run_projection`'s arm as
  `ViewError::Stopped`; a failed read stops every view still running as
  `ViewError::Interrupted` and is reported once, in `FanOut::read`. **A panic
  is not caught** (ADR-0101, accepted by the owner at #127): it unwinds out of
  the call, every open write set is dropped and rolled back, and nothing
  since any view's last commit survives. One view that panics stops all N;
  one task per view through `run_projection` is the containing alternative.
  Over a live batch, N views hold up to N pooled connections at once, so a
  pool smaller than N stops a later view with `Begin` at its acquire timeout.
  Spawning it from generic code asks `run_projection`'s bounds plus
  `St::Error: Send`.
- `happenstance-testkit` (behind `memory`, a default):
  `RecordingProjectionStore`, a `MemoryProjectionStore` that logs each write
  set's `begin`, `commit`, `reset`, `rollback` and bare drop as a
  `BatchCall`, with `RecordingBatch`, its write set, and
  `RecordingStoreError` (#112, the owner's choice on the card). It fails one
  `begin`, or every commit under one checkpoint id, on request. It is the
  instrument for a projection *runner's* tests, which have to tell a rollback
  from a drop; the memory store cannot. Bare flavour only, since its log is
  shared on one thread. Additive; it depends on nothing new.
- `happenstance` (behind `unstable-projection`): `checkpoint_id`, the id the
  runner keys a projection's checkpoint on, `InvalidCheckpointId`, why one
  could not be derived, and `MAX_CHECKPOINT_NAME_LEN`, 238 (PS-25, #107). The
  digest function, its encoding and the `@` separator are pinned by golden
  values and documented on `checkpoint_id`.
- `happenstance` (behind `unstable-projection`): `Delivered<E>`, the event
  `apply` is handed. It exposes `id()`, the origin's `EventId`, `event()` and
  `into_event()`, and a public `Delivered::new(id, event)` so an application can
  unit-test its own `apply`. It has no accessor for the local arrival position
  (SY-21).
- `happenstance` (behind `unstable-projection`): `SendProjection`, the `Send`
  flavour of `Projection`, derived with `trait_variant`. Implement exactly one
  of the two. `trait-variant` is now a direct dependency of `happenstance`,
  under the workspace's existing caret, and adds no crate to the graph.
- `happenstance-sqlite` (behind `projection-store`): a refusable reset (PS-18,
  #118). `SqliteProjectionStore::protect_from_reset` marks a projection
  protected, in the file, for every handle onto it; `reset` of a protected
  projection answers `ResetError::Refused` and runs none of its batch.
  `allow_reset` lifts the mark and `is_protected_from_reset` reads it, since
  `Refused` carries no context. `commit` is unaffected. The SQLite projection
  fixture now declares `RESET_REFUSAL`, so `refused_reset_changes_nothing` runs
  against it rather than reporting a skip.
- Specification: CF-43, `[PROVISIONAL]`, states what a fixture declaring
  `RESET_REFUSAL` commits to. `happenstance-testkit`'s own tests register
  `NoopProtectFixture`, the fixture that declares it and protects nothing, as
  failing `refused_reset_changes_nothing`. No conformance rule changes, and
  the testkit's published change is documentation only.
- `happenstance` (behind `unstable-projection`), documentation: the bounds a
  spawner generic over the projection writes to `tokio::spawn` a
  `run_projection` (#110), each measured load-bearing:
  `S: SendEventStore<Error: Send> + Sync + 'static`,
  `P: SendProjection<Store = St, Event: Send, Error: Send> + 'static` and
  `St: SendProjectionStore<Batch: Send> + Sync + 'static`. `St` is a type
  parameter of the caller's own: written as `P::Store`, the store's futures
  are not `Send` (`E0277`). The `Projection` page compiles both spellings,
  and *Which flavour to implement* now says that `SendProjection` matters
  only where code generic over the projection spawns the run. No code
  changes. Since #101 the projection's bound is
  `Error: Send + Sync`; see `on_error` above.
- `happenstance` (behind `unstable-projection`): skip-and-record (PS-27, #101).
  `Projection::on_error` is handed an `ApplyFailure` and the open batch, and
  answers a `Policy`. `Policy` is `Halt` or `Skip`, `#[non_exhaustive]`.
  `ApplyFailure` is `Decode` or `Apply`, each carrying the event's `EventId`
  and a borrowed source, with `id()` and the `const fn` constructors
  `ApplyFailure::decode` and `ApplyFailure::apply`, so an application can
  unit-test its own `on_error`; it has no accessor for the local position
  (SY-21). Under `Skip`, a record `on_error` writes into the batch commits with
  the checkpoint that moves past the event, or not at all, and the skipped
  event counts toward `chunk`. A failing `on_error` stops the run with
  `ProjectionError::Policy`. Over a batch that is a live transaction, a
  statement the server refuses aborts it, so `Skip` needs a savepoint that
  `apply` sets and rolls back to; the runner sets none, and `Policy::Skip`'s
  page says how (#103).
- `happenstance` (behind `unstable-projection`): `ConvergentProjection`, the
  convergence declaration SY-20 needs (#123). A marker trait a projection of
  either flavour implements to say that its read model does not depend on
  ingest order; a projection that does not implement it is non-convergent
  (SY-22). It has no supertrait, so a generic spawner's bound is #110's plus
  `+ ConvergentProjection`. Nothing checks the claim yet; phase 13's sync
  conformance rule will.

- `happenstance-testkit`: the rule
  `store_accepts_the_guaranteed_minimum_tags_per_batch` (VT-36, #368). It
  appends 128 events of 64 distinct tags each, 8,192 tags in one call, and
  requires every tag of every event back. Neither VT-22's rule nor VT-24's
  writes that product, so a store that meets each floor alone and not the two
  together passed both. **A third-party adapter that passed `0.4.6`'s suite can
  fail this one**, for example by binding every tag row of an append into one
  statement and meeting its driver's parameter limit. That store did not meet
  VT-22 and VT-24 jointly, which the contract already required. A fixture
  whose `MAX_TAGS_PER_BATCH` is below 8,192 now fails the rule on the
  declaration, before anything is written: declaring the smaller number is not
  the fix. Every adapter in this workspace declares either no tags-per-batch
  ceiling or one above the floor.
- **`happenstance-sync-testkit`: `IngestFixture::MAX_TAGS_PER_BATCH`** and the
  ingest rule **`ingest_holds_the_call_to_its_tags_per_batch_ceiling`** (VT-36,
  SY-18; #370). A store that declares a tags-per-call ceiling is held to it over
  the whole `ingest` call, every group and every compensation counted together: a
  call exactly at the ceiling lands, and a call one tag over, spread across groups
  or over only in its compensation, is refused as `IngestError::ExceedsStoreLimit
  { limit: TagsPerBatch, .. }`, class `Split`, with nothing written. The const is
  defaulted to `None`, so an existing fixture still compiles, and a fixture that
  declares nothing reports the rule **skipped** with `NO_TAGS_PER_BATCH_LIMIT`
  and `NO_TAGS_PER_BATCH_LIMIT_REASON`. `MAX_PROVOKED_TAGS_PER_BATCH` (524,288)
  is the most tags the rule allocates in one call. Adding a rule can turn a
  passing adapter's CI red, so pin this crate exactly. The rule does not check
  that the over-ceiling call fits under an events-per-call ceiling:
  `IngestFixture` declares none yet.
  `happenstance-cloudflare`'s ingest fixture and the workerd harness declare
  262,144 and run it, the harness also on the deployed object.
- `happenstance-cloudflare` (documentation only): the README states how a caller
  holding a stub to the object should read the two reset throws a call past the
  platform's wall ends in, the storage-operation timeout and the CPU limit:
  as `Split`, with the two cases where that reading is wrong (#369). Neither
  throw reaches the store, so its `Classify` is unchanged.

### Removed

- **BREAKING (`happenstance`): the `unstable-projection` feature is gone, and
  the typed projection runner needs no feature** (#132;
  [ADR-0066](.kb/decisions/0066-what-1-0-promises.md) §5). `Projection`,
  `SendProjection`, `Delivered`, `run_projection`, `Progressed`,
  `ProjectionError`, `ApplyFailure`, `Policy`, `ConvergentProjection`, `Chunk`,
  `checkpoint_id`, `InvalidCheckpointId`, `MAX_CHECKPOINT_NAME_LEN`,
  `run_fan_out`, `FanOut` and `ViewError` are in every build of `happenstance`,
  whatever features you choose. **If your manifest names
  `happenstance/unstable-projection`, or puts `"unstable-projection"` in
  `happenstance`'s `features`, delete it** — Cargo now refuses to resolve it,
  and nothing you use changes when it goes. A script or CI job that passes
  `--features unstable-projection` (or `happenstance/unstable-projection`) to
  `cargo` fails the same way; drop the flag. If you relied on
  `default-features = false` to keep the runner out of your build, it is in it
  now. It adds no dependency: `futures-core`, the one crate it named, was
  already in your graph through `happenstance-core`. From `0.5.0` the runner is
  covered by semver like the rest of the crate. The entries above marked
  *behind `unstable-projection`* were made while that feature gated the runner
  and exempted it, and they are what a `0.4.x` user who enabled it migrates
  across.

### `0.5.0` trace

Every break `0.5.0` carries, each with the decision that caused it, written on
2026-11-07 against `phase-18` at `0f0e3c3`. It has **hand** rows only, and that
is a finding about the tool rather than about the release. Every change to the
typed runner was made behind `unstable-projection`, and cargo-semver-checks
passes over `unstable-*` features, so measured against `0.4.6` the runner is
new surface rather than changed surface. Each row below was found by reading
every breaking entry above.

**Not run here:** `cargo semver-checks` is not installed on the machine that
wrote this table, and the CI registry step cannot stand in for it: it passes no
`--release-type`, so `0.4.6` to `0.5.0` reads as major and no lint is required.
Before tagging, run `cargo semver-checks check-release --workspace
--baseline-version 0.4.6 --release-type minor`. Any lint it reports that no row
below covers becomes a **T** row.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| H1 | `happenstance` | the `unstable-projection` feature is removed; the tool passes over `unstable-*` features | hand | D6 (AFK batch 9), [ADR-0066](.kb/decisions/0066-what-1-0-promises.md) §5 | Removed |
| H2 | `happenstance` | `Projection::apply` is `async` and is handed a `Delivered<Self::Event>`, was a synchronous `fn` handed `Self::Event` | hand | [ADR-0074](.kb/decisions/0074-projection-apply-is-async.md) | Changed |
| H3 | `happenstance` | `Projection` gains the required associated type `Error`, `apply` returns `Result<(), Self::Error>`, and `ProjectionError` gains a third type parameter with no default | hand | ADR-0074 decision 8 (PS-28) | Changed |
| H4 | `happenstance` | `run_projection` takes `chunk: Chunk`, was `NonZeroUsize` | hand | [ADR-0070](.kb/decisions/0070-the-runner-takes-a-named-chunk.md) | Changed |
| H5 | `happenstance` | the runner reads and commits its checkpoint under `checkpoint_id(&projection)`, was `projection.id()`, so a checkpoint `0.4.x` wrote reads `NeverRun` until adopted; a name over 238 bytes is refused (behaviour) | hand | ADR-0074 decision 9 (PS-25), frozen by [ADR-0102](.kb/decisions/0102-phase-18s-clauses-are-frozen.md) | Changed |
| H6 | `happenstance` | `Projection` gains the provided method `on_error`; only a call site with another trait's `on_error` in scope can become ambiguous (`E0034`) | hand | ADR-0074 decision 5 (PS-27) | Changed |
| H7 | `happenstance-sqlite` | `projection_store::SCHEMA_VERSION` is `2`, was `1`, and a build older than this one refuses a file holding a protected projection; the tool sees no changed value (behaviour) | hand | PS-18 (#118), frozen by ADR-0102 | Changed |
| H8 | `happenstance-testkit` | a new conformance rule, `store_accepts_the_guaranteed_minimum_tags_per_batch` (VT-36), which a store that meets VT-22 and VT-24 only one at a time now fails (behaviour; CF-32) | hand | [ADR-0100](.kb/decisions/0100-cloudflare-declares-a-tags-per-call-ceiling.md) | Added |
| H9 | `happenstance-sync-testkit` | a new ingest rule, `ingest_holds_the_call_to_its_tags_per_batch_ceiling` (VT-36, SY-18), which a store that declares a tags-per-call ceiling and does not hold the whole call to it now fails (behaviour; CF-32) | hand | ADR-0100 | Added |
| H10 | `happenstance` | code generic over the projection that spawns its run can no longer bound it `P: Projection<Store = St> + Send + 'static`, because `apply`'s future is not known to be `Send`; it implements `SendProjection`, new in this release, and writes `P: SendProjection<Store = St, Event: Send, Error: Send + Sync> + 'static` | hand | ADR-0074, #110 | Changed |

**Not a break, recorded so the absence is a decision:** `Progressed::skipped`
is an added field on a `#[non_exhaustive]` struct; `RecordingProjectionStore`
and its types, `run_fan_out` and `ConvergentProjection` are new items; and
`IngestFixture::MAX_TAGS_PER_BATCH` is an associated constant with a default, so
an existing fixture compiles unchanged (Added).

**Pending:** none. ADR-0101, which the fan-out entry cites, was accepted at #127.

## [0.4.6] — 2026-11-02

Additive in API, with one narrowing of published behaviour: `happenstance-cloudflare`
refuses a call carrying more than 262,144 tags in total.

### Added

- `happenstance-testkit`: `Fixture::settle_frontier`, a provided method, and
  the `Settled` enum it returns (CF-42, ADR-0099, #338). A fixture that
  declines `READ_YOUR_OWN_WRITES` overrides it to wait until a read shows every
  row its store holds, and answers `Settled::Visible`. The provided body
  answers `Settled::Nothing` without waiting. The method is additive: a fixture
  written against `0.4.5` compiles unchanged.
- `happenstance-core`: `StoreLimit::TagsPerBatch`, a store's refusal of one
  append for the total tags across its events, and
  `MIN_SUPPORTED_TAGS_PER_BATCH`, its floor of 8,192 (VT-36,
  [ADR-0100](.kb/decisions/0100-cloudflare-declares-a-tags-per-call-ceiling.md),
  #356). The floor is the product VT-22 and VT-24 already oblige, so it asks
  nothing new of a store. Additive: `StoreLimit` is `#[non_exhaustive]`.
  `happenstance` re-exports the constant.
- `happenstance-testkit`: `Fixture::MAX_TAGS_PER_BATCH`, defaulted to `None`,
  and a fifth branch of `append_reports_exceeded_store_limits` that runs when a
  fixture states one (CF-40, VT-36, #356). It accepts exactly the stated total
  spread over several events and requires one more to be refused as
  `TagsPerBatch`, with nothing written, and it fails a fixture whose stated
  total is below its own tags-per-event ceiling or cannot be reached under its
  events-per-batch ceiling. A fixture that states nothing runs as before.

### Changed

- **Behaviour change: `happenstance-cloudflare` refuses a call carrying more
  than 262,144 tags in total**, as `StoreLimit::TagsPerBatch`, before it sends
  any SQL, on `append` and on `ingest`, whose total counts its compensation
  ([ADR-0100](.kb/decisions/0100-cloudflare-declares-a-tags-per-call-ceiling.md),
  accepted by the owner with the narrowing on 2026-11-02, #356). A call that a host, or local `workerd`, accepted above that total is
  now refused; a deployed object reset on one call of 512 events of 1,024 tags
  (524,288, #371), and the ceiling is half that. Every call at or under
  it is accepted as before.
- `happenstance-sync`: an `IngestError::ExceedsStoreLimit` naming
  `StoreLimit::TagsPerBatch` is `FailureClass::Split`, as `EventsPerBatch` is
  (#356). The wildcard arm that would have answered `Park` still answers every
  other limit.

- `happenstance-testkit`: the 83 named rules that read back their own appends
  now call `settle_frontier` after their writes when the fixture declines
  `READ_YOUR_OWN_WRITES` (CF-42, #338). A declining fixture that keeps the
  provided body sees those rules report a skip under `READ_YOUR_OWN_WRITES`
  with its own reason, where they used to read straight after appending and
  fail when the frontier trailed (#272). No assertion changed, and a fixture
  that supports the capability is never asked to settle, so its run is
  unchanged. The `happenstance-postgres` and `happenstance-neon` test fixtures
  override the method and wait for the frontier, with a 30-second deadline.

## [0.4.5] — 2026-10-31

An additive release for consumers that own their SQLite connection.

### Added

- `happenstance-sqlite`: `SqliteEventStore::open_on` applies the schema on a
  connection the caller opened and wraps it, and
  `SqliteEventStore::remint_identity_on` re-mints the store's identity on one.
  Neither sets a pragma, so a file the caller keeps in
  `journal_mode = TRUNCATE` stays there, and `PRAGMA user_version` stays the
  caller's. `open` and `remint_identity` still configure the connection and
  switch the file to WAL (#359).

### Changed

- `happenstance-sqlite`: an ingest in which every event was already held now
  rolls its transaction back instead of committing it. The log is unchanged
  either way. Before, the commit advanced `AUTOINCREMENT`'s sequence by one
  position per skipped event and rewrote the file, so re-importing a journal
  left gaps and changed the file's bytes (#359).

## [0.4.4] — 2026-10-31

### Added

- **`happenstance-sync` and `happenstance-sync-testkit` are published, and
  unfinished** (#108, part E; #199). Their first release replaces the `0.0.0`
  placeholders on crates.io, at the workspace's version, which both now follow
  in lockstep. `happenstance-sync` carries the ports, `SyncPeer` and
  `IngestStore`, the wire messages, and behind `memory` the in-memory reference
  peer and ingest store. `happenstance-sync-testkit` carries the peer, ingest
  and model families; a new rule is a minor of its number, so pin it exactly.
  Neither has a runner (#244) or a network peer yet, and each crate root lists
  the `SY` clauses that are still provisional. A `[FROZEN]` `SY` clause is now
  semver-binding on the published crate, as an `ES` clause is.
  `happenstance-sync-testkit` depends on `happenstance-testkit` as a normal,
  versioned dependency, so `happenstance_testkit::RuleOutcome` is part of its
  public API. Every entry below that says "in a crate that is not published
  yet" ships in this release.

- **A `sync` feature on all four adapters: the ingest port ships** (#108,
  part E). Off by default; with it off, nothing in an adapter's graph or
  public surface changes. With it on, the adapter depends on
  `happenstance-sync`, which turns on `happenstance-core`'s `serde`, and
  re-exports it as `<adapter>::happenstance_sync`. Each adapter's test-only
  ingest code, listed under parts C, D and F below, is what ships:
  - `happenstance-sqlite`: `impl SendIngestStore for SqliteEventStore` (the
    bare `IngestStore` follows), `impl Classify for SqliteEventStoreError`,
    and the variant `OriginPositionOutOfRange`. `sync` turns on `event-store`.
  - `happenstance-postgres`: `impl SendIngestStore for PostgresEventStore`,
    `impl Classify for PostgresEventStoreError`, and the variant
    `OriginPositionOutOfRange`. `sync` turns on `event-store`.
  - `happenstance-neon`: `impl IngestStore for NeonEventStore<T>`, bare only,
    `impl Classify for NeonError`, and the variants `OriginPositionOutOfRange`
    and `MissingIdentity`. `sync` turns on `event-store`, and builds for
    `wasm32`.
  - `happenstance-cloudflare`: `CloudflareIngestStore`, which implements
    `EventStore` and `IngestStore`, bare only; `impl Classify for
    CloudflareEventStoreError`; and the variants `OriginPositionOutOfRange` and
    `RecordedAtOutOfRange`. It is built by
    `CloudflareIngestStore::from_object_state(&DurableObjectState)` or
    `namespaced_from_object_state`, because each call runs inside the object's
    `storage.transactionSync`, which `worker` does not bind: a
    `#[durable_object]` class gets the raw state from `State::_inner` and
    converts it back with `State::from`. A storage with no `transactionSync` is
    refused at construction, so no ingest store exists that cannot transact.
    This is the crate's first Cargo feature.

  Each new variant is last in a `#[non_exhaustive]` enum. VT-10's normative
  sentence, an `IngestStore` "implemented by a store adapter behind an optional
  feature", is now true of the published crates and not only of test code.
  The gate checks both `wasm32` adapters with the feature, runs the Durable
  Object's ingest tests with it, and adds the Cloudflare crate to the `wasm32`
  feature powerset. Each adapter gains `tests/ingest_port.rs`, which names the
  store as an `IngestStore` from outside the crate.

- **The ingest family runs under `workerd`, through the published
  constructor** (#108, part E3). Nothing published moves. `harness/workerd`'s
  Durable Object runs every ingest rule and CF-18's ingest declension check
  against `CloudflareIngestStore::namespaced_from_object_state` over its real
  `DurableObjectState`, so each call is one real `transactionSync`: strictly on
  local `workerd`, warm and cold-started, and strictly on a deployed object. A
  census provokes each reachable ingest failure and retries the identical call
  on the same object; part F's classes for `SqlError::Thrown` hold, and a full
  object cannot be staged (the object's authoriser refuses
  `PRAGMA max_page_count`). A runner-driven bisection measures the largest
  ingest call the runtime commits per event shape, recorded under
  `experiments/durable-object-limits/results/`. `happenstance-cloudflare`'s
  documentation of where its ingest store has run, and of why its classes are
  what they are, says so; its `Classify` impl is unchanged.

- **`happenstance-sync`: the replication message set, in a crate that is not
  published yet** (#114, ADR-0097). Four messages, each its own type
  in `wire::Envelope<T>`: `PushBatch`, `Ack`, the new `wire::PullRequest`, and
  `Pulled<wire::ResumeToken>`. `PushBatch`, `EventGroup`, `ReplicatedEvent`,
  `Ack` and `Pulled` derive `serde`'s traits, and `Watermark` has a hand-written
  pair. The format version stays on every message, and version 1 now names this
  set. Each new wire test names a defect: `a_real_message_is_refused_before_it_decodes`
  detects an envelope that decodes the message before the version;
  `payload_bytes_render_through_the_core_codec` detects a payload carried
  outside `Event`, which renders in JSON as an array of integers;
  `push_batch_preserves_group_boundaries_on_the_wire` detects a push flattened
  to its events; and `a_watermark_decodes_canonical` detects a derived
  `Watermark` that keeps a peer's unsorted marks, which its binary search then
  misses. `a_watermark_decodes_as_advance_folds_it` detects a decoder that
  keeps the first of two marks for one store, across every ordering of five
  marks, and `a_descending_watermark_decodes_canonical` covers strictly
  descending input. `wire::PullRequest` refuses unknown fields, so a JSON push
  routed to the pull decoder is an error rather than a pull from the start of
  the log; `a_json_push_is_refused_as_a_pull_request` detects the derive without
  that attribute. Postcard has no equivalent: an empty push and a first pull
  are the same bytes, which `a_misrouted_postcard_buffer_decodes_as_another_message`
  pins.

- **`happenstance-sync`: ingest has an error of its own, and an unheld own
  identity stops it, in a crate that is not published yet** (#108, part A;
  ADR-0098; SY-38). `IngestStore::ingest` returns
  `IngestError<Self::Error>`, with four arms: `ExceedsStoreLimit`,
  `UnheldOwnIdentity`, `Busy` and `Store`. Every arm means nothing in the call
  was written, save a lost commit reply (see *Changed* below), and `IngestStore::Error` is now bound on `Classify`, so each
  failure states its SY-36 class. An event claiming the store's own `StoreId`
  at a position the store does not hold now refuses the whole call as
  `UnheldOwnIdentity`, class `Stop`, including a claim on a position the same
  call's own compensation took. This is an exception to the frozen SY-1 and
  SY-33, accepted by the owner in ADR-0098. Before, it was ingested, and the local
  append that later reached its position failed on every retry. The remedy is
  VT-6's re-mint, after which the same batch lands. In `happenstance-sqlite`
  this is all `#[cfg(test)]`, so nothing published moves: the spike detects
  the claim with the insert that would have written it, states a class for
  every `SqliteEventStoreError` variant, reports a write lock held elsewhere
  as `IngestError::Busy`, and holds the watermark's statement to the origin
  index with an `EXPLAIN QUERY PLAN` test. Each new test names a defect:
  `an_unheld_own_identity_stops_the_ingest_and_writes_nothing` detects a store
  that writes the claim, or the groups before it; `a_claim_the_calls_own_compensation_would_hide_is_refused`
  detects a store that counts a claim meeting its own fresh compensation as a
  re-delivery, committing two events under one identity; `local_appends_are_not_wedged_after_a_refused_claim`
  detects the old wedge; `a_claim_lands_as_foreign_after_the_store_is_reminted`
  detects a policy the remedy cannot clear; `ingest_while_another_connection_holds_the_write_lock_is_busy`
  detects a failed `BEGIN IMMEDIATE` reported as `Store`; and
  `watermark_reads_the_origin_index_without_a_sort` detects a `GROUP BY` the
  index cannot serve, such as `origin_store || ''`.

- **`happenstance-sync`: an in-memory ingest oracle, and `happenstance-sync-testkit`'s
  ingest family, in crates that are not published yet** (#108, part B).
  Recorded here because CF-29 asks every conformance rule for an entry, not
  because anything ships. `MemoryIngestStore`, behind `happenstance-sync`'s
  `memory` feature, is both an `EventStore` and an `IngestStore`, built from
  `happenstance-core`'s public API alone; it passes the whole event-store suite,
  and a differential test holds its `read` to `MemoryEventStore`'s. A store
  adapter mounts the family with `ingest_store_conformance!` over an
  `IngestFixture`, and `MemoryIngestFixture` is the reference. Each wrong store
  is in the crate's `tests/wrong_ingest_stores.rs`, where a test runs the whole
  family against it and asserts it fails exactly its rule.

  **`ingest_preserves_origin_identity`** (VT-5, with VT-9's recorded time). The
  defect it detects is a store that re-mints an ingested event under its own
  identity, keeping the origin's only for its own dedupe and watermark so every
  count still adds up, or one that restamps the event with its arrival time.
  Either makes the same fact two different events on two peers.

  **`ingested_events_land_above_the_local_head`** (SY-5). The defect it detects
  is an order-preserving merge: a store that inserts an ingested event where its
  origin numbered it, below its own head, and renumbers what follows, so a
  projection whose checkpoint had already passed that position never sees it.

  **`dedupe_reaches_identity_without_decoding`** (SY-12, with SY-11's store
  half). The defect it detects is content-keyed dedupe, which drops a second
  origin's byte-identical fact as though it were the first one again, and a
  store that writes a group's compensation again when the whole group was a
  re-delivery. Every payload in it is bytes no codec parses, so it also detects
  a store that decodes a payload to reach its dedupe key and skips what it
  cannot parse.

  **`an_unheld_own_identity_stops_the_ingest`** (SY-38). The defect it detects
  is any store that lets an unheld claim on its own identity through: one that
  drops the claim as a re-delivery and writes the rest, one that checks only a
  batch's first event, one that commits group by group and keeps the groups
  before the claim, and one that skips a claim meeting the call's own
  compensation, committing two events under one identity. It also rejects the
  over-refusal of a held echo, which is an ordinary re-delivery. A store that
  leaves a gap before its compensation is reported as skipped for the hidden
  claim, not passed. SY-33's rule, which must exempt this refusal (ADR-0098),
  is not written yet, and the exemption is carried forward to it.

  `happenstance-sqlite` gains only test code, which mounts the family on its
  ingest spike, and a path-only dev-dependency that cargo strips on publish.

- **`happenstance-sync-testkit`: three rules from the LiveStore audit, in a
  crate that is not published yet** (#242). Recorded here because CF-29 asks
  every conformance rule for an entry. `IngestFixture` gains defaulted items, so
  every fixture written before them still compiles: `MID_GROUP_FAULT` and
  `arm_mid_group_fault`, and three per-event ceilings. `ingest_store_conformance!`
  now also emits `every_declined_capability_is_stated_by_this_fixture`, CF-18's
  check that a declined capability carries the fixture's own reason. The
  in-memory oracle declines the fault and declares no ceiling, so it reports
  the first two rules as skipped, with reasons; the faithful wrong store and the
  SQLite ingest spike run them.

  **`ingest_group_is_atomic_under_a_mid_group_fault`** (SY-30). The defect it
  detects is a store that, with a fault armed between two rows of one ingest
  group, keeps part of the group: one that writes a decided call in separately
  committed chunks, and one that commits a group's foreign rows and its
  compensation as two writes, which leaves a losing event with nothing
  answering it. It also detects a store that rolls the group back and answers
  `Ok`, and a fixture whose armed fault never fires.

  **`ingest_validates_every_event_not_the_head`** (SY-18). The defect it detects
  is a store that holds only the first event of each group to the per-event
  ceilings it declares, so an event over one behind the head is written; one
  that never checks the compensation it writes itself; and a ceiling off by
  one, which refuses an event exactly at the declared limit.

  **`ack_never_confirms_a_non_durable_event`** (SY-31). The defect it detects
  is a peer that acknowledges a push on admission and commits it later, so a
  handle dropped in between has confirmed events the peer never held. A
  spoke's confirmation watermark then passes the lost write, and SY-24's
  forwarding never offers it again. A peer that confirms nothing is reported
  as skipped, not passed.

  `happenstance-sqlite` gains only test code: its ingest fixture arms the fault
  with an `AFTER INSERT` trigger and mirrors its data and tag ceilings.

- **`happenstance-postgres`: the ingest port runs here too, in test code only**
  (#108, part D). Nothing published moves. `src/event_store/ingest.rs`, under
  `#[cfg(test)]`, implements `happenstance-sync`'s ingest port over the row
  writer `append` uses: append's private `insert_batch` now builds its `INSERT`
  through a shared writer, and ingest sends that same text with an
  `ON CONFLICT` clause on the origin index added. It is VT-10's second run, and
  the first against a store whose writers do not serialise. An unheld claim on
  the store's own identity is judged against the snapshot the transaction takes
  first, so a claim meeting a row this call wrote, or one another transaction
  committed during it, is refused. The ingest family is mounted on it and runs
  in CI's `live-postgres` job, with #242's items stated as SQLite's fixture
  states them: the fixture arms SY-30's fault with an `AFTER INSERT` row
  trigger that counts the rows one transaction inserts, and mirrors the data
  and tag ceilings append enforces, declaring no metadata ceiling because the
  store imposes none. SY-30 and SY-18 run; SY-38's rule reports its hidden-claim half as
  skipped here, because a refused call has already consumed sequence values,
  and `a_claim_the_calls_own_compensation_would_hide_is_refused` and
  `a_claim_on_a_row_committed_during_the_call_is_refused` verify that half
  directly. No rule is added, so no defect sentence is owed. Two path-only
  dev-dependencies, `happenstance-sync` and `happenstance-sync-testkit`, which
  cargo strips on publish.

- **`happenstance-neon`: the ingest port runs here too, in test code only**
  (#108, part C). Nothing published moves. `src/event_store/ingest.rs`, under
  `#[cfg(test)]`, implements `happenstance-sync`'s ingest port over the endpoint
  with no interactive transaction. It is VT-10's third run. The ingest
  statement Neon only spelled until now is sent, built from append's insert
  builder with the conflict clause on the origin index, as the first of two
  statements in one request at `REPEATABLE READ`. The write records the first
  claim on this store's own identity that landed in a transaction-local
  setting, and does not write the call's compensations when one did; the
  second statement is a constant that raises SQLSTATE `HS038` naming it, which
  rolls the whole request back, so an unheld claim refuses the call and writes
  nothing (SY-38). A claim meeting a row another transaction committed during
  the call fails serialisation instead, and is `Busy`. Compensation positions
  are drawn after every foreign row of the call, so a claim on one is a claim
  that landed. The ingest family is mounted on it and runs in CI's `live-neon`
  job, with #242's items stated as the other SQL stores state them: an
  `AFTER INSERT` trigger arms SY-30's fault, and the data and tag ceilings are
  mirrored, with no metadata ceiling. SY-38's rule reports its hidden-claim
  half as skipped here, as on Postgres, and
  `a_claim_on_the_position_the_calls_own_compensation_would_take_is_refused`
  verifies that half directly. No rule is added, so no defect sentence is
  owed. The same two path-only dev-dependencies as Postgres.

- **`happenstance-cloudflare`: the ingest port runs on the Durable Object, in
  test code only** (#108, part F). Nothing published moves.
  `src/event_store/ingest.rs`, under `#[cfg(test)]`, implements
  `happenstance-sync`'s ingest port over the row writer `append` uses: append's
  `INSERT` is now built once by a shared function and issued per row by a
  shared `insert_row`, and ingest issues that same text, then stamps the
  foreign origin with an ingest-only `UPDATE OR IGNORE … RETURNING` whose
  conflict is the dedupe. It is VT-10's fourth run. A Durable Object refuses
  `BEGIN` and `SAVEPOINT` through `exec`, so each call runs inside one
  `ctx.storage.transactionSync`, reached through `js_sys` with no new
  dependency, and held by a wrapper that owns the storage object; a refused
  call rolls back every row and the sequence counter. The ingest family is
  mounted on it on wasm32 under the gate's Node shim, with a `BEFORE INSERT`
  trigger arming SY-30's fault and all three ceilings mirrored from the ones
  append declares. Every rule runs, SY-38's hidden-claim half included, which
  makes this the second adapter after SQLite to report that half run rather
  than skipped. Two `#[cfg(test)]` error variants carry the origin position and
  recorded time a Durable Object cannot store. `happenstance-sync-testkit`
  gains `emit_ingest_wasm!` and a `wasm32` twin of its reference ingest harness.
  No rule is added, so no defect sentence is owed. The same two path-only
  dev-dependencies as Postgres. The `workerd` harness gains a probe of the
  `transactionSync` properties the design rests on.

- **`happenstance-sync-testkit`: the replication suite's first two rules,
  in a crate that is not published yet** (#111). Recorded here because CF-29
  asks every conformance rule for an entry, not because anything ships: the
  crate is `publish = false` until phase 13 decides its release, as
  `happenstance-sync` is. A peer adapter mounts it with
  `sync_peer_conformance!`, and `MemorySyncPeer` is the reference peer.

  **`ingest_never_rejects`** (SY-1). The defect it detects is a peer that
  re-evaluates the append condition travelling with a group against what it
  already holds, and drops or refuses the second of two conflicting facts. Each
  fact was valid where it was decided, and refusing one guarantees the two logs
  never converge.

  **`compensation_is_atomic_with_the_losing_event`** (SY-2, the transport's
  half). The defect it detects is a peer that splits a losing event from the
  compensation that rode with it — by storing what it is pushed one event per
  group, or by paging pulls by event count and ending one inside a group — so a
  reader commits the loser with nothing resolving it. It does **not** reject
  compensate-after-commit, the authoring-side defect SY-2 itself names: that
  happens before anything reaches a peer, and the rule for it is tracked by
  #320.

  The wrong implementations are in the crate's `tests/wrong_peers.rs`, and a
  test there runs the whole enumeration against each and asserts it fails
  exactly its rule. The suite also executes on `wasm32-unknown-unknown`, under
  the gate's `wasm32 run of the conformance rules`.

- **`happenstance-sync`: a peer's error states its failure class** (#243), as
  ADR-0026 decided. `SyncPeer::Error` is now bounded on `Classify`, whose one
  method returns a `#[non_exhaustive]` `FailureClass`: `Transient`, `Split`,
  `Park` or `Stop`. `SyncError` and `MemoryPeerError` implement it. Neither crate
  is published, so the new bound breaks no consumer.

  **`every_refusal_states_its_class`** (SY-36), in `happenstance-sync-testkit`.
  The defect it detects is a peer that reports every failure as one class, so a
  runner retries a batch that can only ever be split, or halts an edge that one
  retry would have recovered. The fixture drives its peer into each refusal it
  can produce and declares that refusal's class, through the new required
  `SyncFixture::refusals`; the rule compares. A peer that honours its own
  limits can declare its oversized-push refusal with `oversized_push_refusal`;
  a peer declaring `max_batch_bytes` above 64 MiB must provoke its own, because
  the helper will not allocate a batch that size. SY-36 stays `[PROVISIONAL]`:
  its falsification test needs the real peers, which do not exist yet.

- **`happenstance-sync`: a pull says whether more is waiting** (#245). `Pulled`
  gains a `waiting` field, a `Waiting` of `Nothing`, `Unknown` or
  `Events(NonZeroU64)`, so a runner told `Nothing` stops without spending one
  more round trip on an empty pull. `Pulled::new` says `Unknown`, which is never
  a lie; a peer that can tell says more with `Pulled::with_waiting`, and
  `Waiting::counted` turns a count into the right case. `MemorySyncPeer` counts
  what lies past the token it returns. The field is a shape change on the
  wire, so `wire::FORMAT_VERSION` is now 2, as ADR-0097 §3 requires; neither
  crate is published, so no consumer is affected.

  **`nothing_waiting_means_the_next_pull_is_empty`** (SY-37, minted
  `[PROVISIONAL]`), in `happenstance-sync-testkit`. The defect it detects is a
  peer that says nothing is waiting because its page ran out rather than its
  log, so a runner that believes it stops short and leaves the rest of the log
  for the next wake. The rule writes two logs — 257 small events for a page the
  event count ends, and one sized from the declared limits for a page the byte
  budget ends, so a peer that reads any short page as the end is caught —
  follows the tokens, and pulls once more after the first `Nothing`: that pull
  must be empty. A peer that never says `Nothing` passes, and a wrong `Events`
  count is not checked, because it is advisory. A peer that shows no page
  boundary on either log is reported as a skip, because the rule could not
  have failed it, and the skip names its cause (#326): `NO_SECOND_PAGE` when
  one pull carried each log, and `LOG_REFUSED` when the peer refused a push its
  own declaration admits, with `COUNT_LOG_REFUSED_REASON` or
  `BYTE_LOG_REFUSED_REASON` saying which log. The two need opposite fixes. The
  byte-cut log goes one event to a push, each sized from `max_event_bytes`, so
  refusing it is SY-18's to judge, and a peer that overstates only
  `max_batch_bytes` takes it and pages. A refused count-cut log is a lie about
  the batch limits, which `peer_takes_a_batch_at_its_declared_limits` judges
  (#337); the skip names it only when the byte-cut log did not page.

- **`peer_takes_a_batch_at_its_declared_limits`** (SY-18), in
  `happenstance-sync-testkit` (#337). The defect it detects is a peer whose
  declared `max_batch_events` or `max_batch_bytes` are larger than what it
  takes: a push at the declared corner is refused, so a runner that honoured
  the declaration is refused anyway and learns the real limit at ingest. The
  rule reads `limits()` once and pushes two batches of single-event groups:
  `max_batch_events` events with empty payloads, then as many again carrying
  `max_batch_bytes` between them, none over `max_event_bytes`. Each must be
  admitted by the declaration, land with every event acknowledged as
  appended, and come back byte for byte. The pushes are capped at
  `MAX_PROVOKED_BATCH_EVENTS`, a new constant of 4,096 events, and at
  `MAX_PROVOKED_BATCH_BYTES`. Its wrong implementations are in
  `tests/wrong_peers.rs`: a peer that takes fewer events than it declares, one
  that declares twice the batch bytes it enforces, two that refuse *at* the
  declared count or bytes, and one that stores only the head of a large push
  and acknowledges all of it. It does not judge a peer that accepts more than
  it declares, a pull over the declaration, or the refusal one byte over,
  which stays SY-36's `Split`. `COUNT_LOG_REFUSED_REASON` now names this rule.

- **`peer_declares_its_own_limits`** (SY-18), in `happenstance-sync-testkit`
  (#121). The defect it detects is a peer whose declared `PeerLimits` admit an
  event its ingest then refuses, so the failure is found at ingest, after the
  origin has committed, rather than prevented by a runner that read the limits
  first; and a peer that declares `max_event_bytes` below VT-21's 65,536-byte
  floor. The rule reads `limits()` before it pushes anything, pushes
  Turnstile's 340,000-byte seat map only if the declaration admits it, and then
  pushes two events at the declared boundary, one carrying its bytes in data
  and one in metadata, each with a 255-byte type and 64 tags of 255 bytes.
  Each must land, acknowledged as appended, and come back whole. Its wrong
  implementations are in `tests/wrong_limits.rs`, one per check: KV peers that
  declare no value cap, the raw value cap, a byte below the floor, a
  declaration that changes between reads, or room for no event at all; and KV
  peers that cap metadata at 1,024 bytes without declaring it, truncate large
  data, or acknowledge a large event as skipped. It does not check
  `max_batch_bytes` or `max_batch_events` on their own: those are not limits on
  an event.

  **`KvCappedFixture`**, the peer SY-18's marker names: a 128 KiB cap on each
  value, which reserves the envelope at the contract's floors and declares
  114,465 bytes per event. It refuses a value over the cap whole, as
  `KvPeerError::ValueTooLarge`, class `Park`. Across the peer set the floor
  reads 65,536 = `MemorySyncPeer` < 114,465 for this fixture < 131,072 for the
  Neon store < 1 MiB for the other stores. SY-18 stays `[DEFERRED]` and VT-21
  `[PROVISIONAL]`: moving either marker is the owner's decision.

- **`happenstance-sync-testkit`: the model family, seeded peer topologies
  behind a new `proptest` feature** (#246). Not published, and recorded because
  CF-29 asks every conformance rule for an entry. `sync_model_conformance!`
  opens one fixture per node of a generated topology of three to six peers,
  drives push and pull from one seed through writes, partitions, lost acks,
  duplicated pushes and delayed pages, and judges every peer at quiescence
  against a model of its own. A failure prints its seed in hex and the smallest
  scenario it shrank to. Three scenarios pinned by value run before any
  generated case. The wrong peers are in `tests/wrong_topologies.rs`, which pins
  every rule's verdict against each.

  **`transitive_convergence_over_a_partial_mesh`** (SY-24, SY-4). The defect it
  detects is a peer that quarantines what it accepted: it acknowledges a guarded
  group as appended and holds it back for review, so the event is never handed
  back and a peer two hops away never sees it. It also detects a peer that
  dedupes by the highest position seen per origin, which drops an event that
  arrives after a later one from the same origin, under SY-1. And it detects a
  peer whose caught-up resume token points one group past the end of its log:
  the next group it takes in is never forwarded along a lane that had caught
  up, under SY-24.

  **`redelivery_of_an_accepted_group_is_a_no_op`** (SY-11). The defect it
  detects is a peer that dedupes per batch rather than per event: a page half of
  which it already holds (SF-03) is applied whole, the half it held is appended
  a second time, and the acknowledgement counts it as new.

  **`forwarding_order_is_arrival_order`** (SY-25). The defect it detects is a
  peer that re-sorts what it forwards by `EventId`. The order looks tidy, and a
  downstream scalar cursor skips an old event that arrived late, for ever.

### Changed

- **`happenstance-sync`: `IngestStore::ingest`'s `# Errors` names its one
  exception** (#108, part E). It said every error means nothing in the call
  was written. Parts C, D and F each found the case that sentence cannot
  promise: a `Store` error raised after the commit was sent, whose reply was
  lost, may follow a commit. The documentation now says so, and that
  re-delivering the call converges, because an event the store already holds
  is a skip (SY-11). No signature changes; publication is what turned the
  sentence into a promise.
- **`happenstance-testkit`: `ops_agree_with_the_model` runs on a fixture that
  declines `READ_YOUR_OWN_WRITES` instead of skipping** (#79, IMPL-7). Such a
  fixture is held to a trailing model. A full read must be a prefix of what was
  accepted that never shrinks, and each read must be explained by some frontier
  between the full reads around it. Each condition verdict is predicted from
  what the store holds, with an unknown position bounded by its neighbours, and
  deferred when it cannot be decided yet. It reads no clock and never waits
  (CF-33). The rule still reports `Ran`, and no signature changed. It runs
  weaker than the strict model, and the rule's rustdoc lists what it no longer
  catches: an accepted write that never appears, part
  of a batch shown before the rest, a read missing its newest events while the
  frontier moved, and a verdict nothing later decides. Run at zero lag against
  every wrong store in the testkit's registry, it misses none the strict model
  catches. It assumes, and checks, that visibility never moves backward, which
  no clause states yet. **This can turn a passing adapter red**: a declining
  fixture that skipped this rule now has to pass it. `happenstance-postgres` and
  `happenstance-neon` decline the capability, so their live CI jobs now run the
  rule and check that it did. The rustdoc argument that no weakening could
  supply an oracle for the verdict is rewritten, because it held only for a
  prefix-only weakening. The design and its decisions are recorded on #79.
- **`happenstance-sync`: `Ack`'s `appended` and `skipped` are `u64`, not
  `usize`** (#114, ADR-0097). They cross the wire, so their width is
  fixed. The crate is not published, so no consumer is affected.
- **`happenstance-sync`: `MemorySyncPeer` dedupes by exact `EventId`** (#246).
  It used to treat any position at or below the highest it had seen from an
  origin as already held. So when a delayed page made an origin's lower position
  arrive after its higher one, it acknowledged the event as skipped, dropped it,
  and no downstream peer ever saw it. The model family found this in the
  reference peer. `Ack::confirmed` still reports the high-water mark per origin,
  which can now claim a position whose predecessor the peer does not hold. No
  signature changed, and the crate is not published.
- **`happenstance-sync`: `IngestStore::store_id` is `async` and fallible**
  (#108, part E0). It is now `async fn store_id(&self) -> Result<StoreId,
  Self::Error>`, by the owner's decision, so a store that keeps its identity
  in a row it must read, as Postgres and Neon do, can implement the port
  without a wrapper that reads it first. An `Err` means the store could not
  read its identity, so ingest cannot proceed, and the adapter error's
  `Classify` states the class. `happenstance-sync-testkit`'s ingest rules await
  it, and each reports a failed read as a violation of its own clause;
  `every_rule_reports_a_store_that_cannot_read_its_identity` runs the family
  against a store whose read fails. The Postgres and Neon ingest wrappers, both
  `#[cfg(test)]`, are kept for now and answer from the identity they read.
  Neither `happenstance-sync` nor `happenstance-sync-testkit` is published, and
  the Postgres/Neon wrappers are `#[cfg(test)]`, so no consumer is affected.
- **`happenstance-postgres`: the ingest port is on `PostgresEventStore`, not a
  wrapper** (#108, part E1). The test-only `PostgresIngestStore` and its
  `async fn open` are gone. The port's `store_id` is the store's own identity
  read, cached per handle, the one `append` stamps from. An ingest asks for it
  after the ceilings and the origin-position check, so those refusals still
  never reach the wire, and a failed read is `IngestError::Store`. Tests that
  need no server seed the private cache. All of it is still `#[cfg(test)]`, so
  nothing published moves.
- **`happenstance-neon`: the ingest port is on `NeonEventStore<T>`, not a
  wrapper** (#108, part E1). The test-only `NeonIngestStore<T>` and its
  `async fn open` are gone. The port's `store_id` reads the meta row on every
  call, in one read-only round trip, and caches nothing, as `append` caches
  nothing (ADR-0086), so a re-mint is answered by the next call. `ingest` does
  not ask for it: its statement judges a claim against the meta row it reads.
  The scripted test that pinned one read at `open`,
  `the_identity_is_read_once_at_open`, is replaced by
  `store_id_reads_the_meta_row_on_every_call` and
  `store_id_reports_an_absent_meta_row_as_missing_identity`. Still
  `#[cfg(test)]`, so nothing published moves.
- **`CloudflareEventStore::remint_identity` is now run across a real bookmark
  restore** (#298). Test harness only; no behaviour or signature changed. The
  deployed leg of the `workerd` CI job restores a Durable Object to a bookmark,
  re-mints, and shows that no `EventId` is reissued for a different event, beside
  a control that skips the re-mint and does reissue one. It is asserted when the
  restore runs and recorded when it cannot, and it runs on the deployed object
  only, because local `workerd` does not implement a restore.

## [0.4.3] — 2026-10-14

### Added

- **`happenstance-cloudflare`: `CloudflareEventStore::remint_identity`, for
  after a point-in-time restore** (#262). Restoring a Durable Object to a
  bookmark rolls back its `StoreId` row and its position counter together, so a
  restored object re-issues `EventId`s it already gave to other events, and a
  replication peer drops the new events as duplicates. Call it on every log in
  the object before the restored object accepts its first append. The crate
  README's *After a point-in-time restore* section has the procedure. It mirrors
  `SqliteEventStore::remint_identity`. The platform gives an object no way to
  detect a restore, so the call is the deployment's to make.

### Changed

- **`happenstance-cloudflare` reads its `StoreId` on every append** (#262),
  rather than once per handle. Each append issues one more single-row `SELECT`.
  A handle that was built or cloned before a re-mint now stamps the new identity
  instead of the retired one. An append through a handle whose `store_meta` row
  is gone now refuses with `CloudflareEventStoreError::Sql` instead of stamping a
  cached id. No signature changed.
- **`happenstance-cloudflare` is now run across a real restart of its Durable
  Object** (#262). Documentation only; no behaviour or signature changed. The
  `workerd` CI job runs five rules whose halves sit on either side of an eviction
  and of a hibernation through `workerd`'s own inactivity timer: acknowledged
  writes are read back under the `EventId`s they had, `head()` survives, the next
  append lands above every earlier position with the log intact, and an append
  condition captured before the restart still binds. Three wrong stores are shown
  failing them across an eviction: one keeping its log in the object instance,
  one caching its high-water position there, and one minting its store identity
  per instance. The README no longer says eviction and hibernation are not
  exercised. The same job shows an idle object holding the store, with and
  without a partly read stream, evicted by that timer, beside a control holding
  a pending timer that is not.

## [0.4.2] — 2026-10-13

### Added

- **`QueryItem::of`, a query item you can build without a `Result`** (#83).
  `QueryItem::of(first, rest, tags)` takes the first `EventType` as its own
  parameter, any further types, and a `Tags`, and returns `QueryItem`.
  `QueryItem::new` fails in two ways, and a caller holding built `EventType`s
  can reach neither: the types are already validated, and a separate first
  parameter means the item always constrains a type. So `of` is total, and
  `QueryItem::of(ty, [], tags)` needs no `?`. It sorts and deduplicates through
  the same private helper as `new`, so equal inputs give `==` items through
  either constructor. `new` stays fallible, for strings and for sequences that
  might be empty, and so does `of_types`, its tagless form
  ([ADR-0069](.kb/decisions/0069-queryitem-gains-a-total-constructor.md)).
- **The API documentation carries the project's badge** (#173). Each published
  crate's rustdoc pages show the happenstance badge as the sidebar logo and the
  browser favicon, served from `assets/brand/favicon.svg` on `main`. This is
  documentation only; no code or behaviour changed.
- **A store can now refuse an event for its metadata, and say so** (#92,
  [ADR-0043](.kb/decisions/0043-event-metadata-gets-a-refusal-channel-with-no-floor.md)).
  `happenstance-core`'s `StoreLimit` gains `MetadataLen`. Before this, a store
  that could not hold an event's `metadata` had no conformant way to refuse it:
  `AppendError::Store` is forbidden for capacity refusals, and `EventDataLen`
  names `data`. `StoreLimit::MetadataLen.guaranteed_minimum()` is `0`, because
  the contract guarantees no metadata capacity. `StoreLimit` was already
  `#[non_exhaustive]`, so a `match` on it already has a wildcard arm and keeps
  compiling.
- **`happenstance-testkit`: `Fixture::MAX_METADATA_LEN`, defaulting to `None`.**
  A fixture that states one makes `append_reports_exceeded_store_limits` check
  metadata at exactly that size is accepted, and one byte more is refused as
  `MetadataLen`. A fixture that leaves it `None` runs exactly as before. The
  skip the rule reports when a fixture states no ceiling now names all four
  constants, so the `NO_STORE_LIMITS` string has a fourth name in it. Compare
  against the constant, not the text.
- **`happenstance-testkit`: `contains_event_id_reports_a_held_row_above_the_frontier`,
  and the capability it runs behind** (#109,
  [ADR-0095](.kb/decisions/0095-es-41-membership-means-held.md)). ES-41 now says
  what `contains_event_id` means where ES-10's frontier separates a committed row
  from a visible one: **held**. The probe MUST answer `true` for a row the store
  has committed and the frontier has not yet passed. `happenstance-postgres` and
  `happenstance-neon` already answered that way, so no published behaviour changes;
  their notes at the method cite ADR-0095 in place of "recorded, not settled".
  The rule appends an anchor, asks the fixture to arm and requires the answer
  `Armed::Staged`, appends again, requires that `read` not show the second event,
  and then requires `Ok(true)` from the probe. The defect it rejects is
  `FrontierFilteredMembershipStore`: a probe with the read path's frontier
  predicate copied in. `UnarmedFrontierFixture`, the forgotten override, pins the
  arming check, and `EmptyArmFrontierFixture`, an override that answers `Staged`
  and arms nothing, pins the staging check.

  `Fixture` gains `HELD_ABOVE_FRONTIER`, defaulted to a declension whose reason is
  the new public constant `UNSTATED_HELD_ABOVE_FRONTIER`, and
  `arm_held_above_frontier`, which returns the new public enum `Armed`. Its
  provided body arms nothing and answers `Armed::Nothing`. A store with no
  frontier needs no change and reports one more skip. Adding a rule is a testkit
  minor that can turn an adapter's CI red, and here one fixture shape does: CF-18's
  `every_declined_capability_is_stated_by_this_fixture` now rejects a fixture that
  declines `READ_YOUR_OWN_WRITES` and inherits `HELD_ABOVE_FRONTIER`'s default,
  because for that fixture the default's "no frontier" is false. State the
  declension, or support the capability and override `arm_held_above_frontier`.
  The Postgres and Neon fixtures support it with a `BEFORE INSERT` trigger that
  lifts the new row's `xact_id` above any frontier.
- **`AppendCondition::after_every_guard` and `after_every_guard_opt`** (#85,
  [ADR-0096](.kb/decisions/0096-vt-30-is-frozen-and-after-every-guard-names-its-scope.md)).
  They do what `after` and `after_opt` always did, and the name now says so: the
  boundary goes on **every** guard already in the condition. If you call one after
  `and_guard`, it overwrites the boundary `and_guard` set and widens what the
  condition tolerates, so call it first. Both doc blocks and `and_guard`'s now say
  this, and two unit tests pin the order. VT-30 is now `[FROZEN]`, so from `1.0.0`
  a setter that fills only unset boundaries would be a breaking change.

### Changed

- **`happenstance-testkit`: `fixtures::condition_after(query, 0)` checks the whole
  log** instead of panicking (#85). No position is zero, so "after zero" means
  "after nothing", and the result now equals `fixtures::condition(query)`. Every
  other position behaves as before. Nothing in the suite passes `0`, and a test of
  your own that relied on the panic now gets a whole-log guard instead.

### Deprecated

- **`AppendCondition::after` and `after_opt`**, in favour of `after_every_guard`
  and `after_every_guard_opt`. They behave exactly as before and are **kept through
  1.x**; only a 2.0 can remove them. The fix is a rename. A crate built with
  `-D warnings` sees the deprecation as an error until it renames.

### Changed

- **Behaviour change: `happenstance-cloudflare` refuses metadata over 524,288
  bytes (512 KiB)**, as `StoreLimit::MetadataLen`, before it sends any SQL. An
  event with more metadata was accepted before and is now refused; metadata up
  to that size is accepted as before. The number is carved from Cloudflare's
  documented 2 MB row limit, read as 2,000,000 bytes, so one event at all four
  ceilings is 1,835,264 bytes and still fits
  ([ADR-0093](.kb/decisions/0093-cloudflare-metadata-ceiling-is-carved-from-the-documented-row-limit.md),
  accepted by the owner with the narrowing on 2026-10-12).

- **A projection store that keys a checkpoint on anything but the id's exact
  bytes is now ruled out for good** (#81). No behaviour changed. PS-39 says a
  store keys a checkpoint on the `ProjectionId`'s exact bytes, so two ids that
  differ in any byte are two checkpoints, and no store folds case, trims, pads or
  normalises them. Its rule, `projection_ids_round_trip_by_bytes`, already passed
  on the in-memory, SQLite and both Postgres stores. It has now also passed on a
  live Neon endpoint in CI, and Neon was the last projection store in the
  workspace that had not run it. PS-39 is `[FROZEN]`, so from `1.0.0` loosening
  it, or narrowing which ids `ProjectionId::new` accepts to suit a store, is a
  major release
  ([ADR-0094](.kb/decisions/0094-ps-39-is-frozen-on-a-live-neon-run.md)).
- **`happenstance` now documents two typed-layer rules it always had** (#93). No
  behaviour or signature changed.
  - A tuple boundary folds one domain enum. Every member must share the first
    member's `Boundary::Event`, so a tuple over two different enums is not a
    `Boundary`. The two-model tuple's documentation now says so, with a
    `compile_fail` example. To check two enums under one append condition, merge
    them into one enum or use `happenstance-core` directly
    ([ADR-0090](.kb/decisions/0090-one-boundary-folds-one-domain-enum.md)).
    `Boundary::Event`'s doc no longer claims that adding an item to a sealed trait
    would break you. The seal is what makes such an addition free.
  - `Decision::then(&[])` asserts that the decision emitted nothing. A decision that
    emitted an event fails it. There is no `then_nothing()`, and `commit`'s
    `decide` closure gets no separate "nothing to do" signal
    ([ADR-0091](.kb/decisions/0091-then-empty-asserts-nothing-was-emitted.md)).
- **`happenstance-core` now checks, in your build, the shape `trait-variant`
  gives it** (#88). `SendEventStore`, `SendProjectionStore`, and the impls that
  make each of them an `EventStore` or a `ProjectionStore` too, are generated by
  the `trait-variant` proc macro. This workspace requires it as
  `trait-variant = "0.1.3"`, a caret, so your build can resolve a newer `0.1.z`
  than the one this workspace's `Cargo.lock` pins. Until now every check on that
  shape was a test, and tests do not compile in your build. A compile-time
  assertion in the library now does. It fails with `error[E0277]` inside
  `happenstance-core`, at a line that names what moved, if a release stops
  making a `SendEventStore` an `EventStore` (or the projection twin), or stops
  making the `Send` flavour's `append` and `begin` futures and `read` stream
  `Send`. Without it, a release that dropped the blanket impl compiled
  `happenstance-core` green, and the error arrived later, in your own generic
  code. It adds no public item and changes nothing on `0.1.3`. The caret stays.
  An exact `=0.1.3` pin would have put a resolver conflict in front of anyone who
  meets `trait-variant` through another crate. A new weekly CI job,
  `floating dependencies (unlocked resolve)`, runs `cargo update` and then builds
  and tests the workspace, so a new release is seen here first. It is not a
  required check. ES-7, that a downstream crate may implement the bare flavour
  directly, is now `[FROZEN]`
  ([ADR-0092](.kb/decisions/0092-the-trait-variant-caret-stays-behind-a-derivation-contract.md)).

## [0.4.1] — 2026-10-12

### Added

- **Every published crate's README states its MSRV and the rule for raising it** (#201).
  This is documentation only. The floor stays at 1.97.1. After `1.0.0` it rises
  only in a minor release, only to a Rust stable at least six months old, and
  always with an entry here naming the old floor, the new one and what forced
  it ([ADR-0067](.kb/decisions/0067-msrv-after-1-0-rises-are-bounded.md)). Each
  README also says what protects you from a rise: your own workspace's
  `resolver = "3"`, and `cargo update`'s *to latest Rust 1.xx compatible
  versions* is how you can tell it is in effect. `cargo xtask lints` now fails if
  any README in the release set has no such section, or states a floor its
  manifest does not declare.

### Changed

- **What `EventType::new` and `Tag::new` refuse is now a promise, and the
  documentation counts it correctly.** No behaviour changed. VT-14 was
  provisional until someone showed that real right-to-left identifiers pass the
  check. `experiments/identifier-validation/` ran the shipped validator over every
  Unicode scalar value in three positions, with 0 disagreements, and over 51
  Arabic, Hebrew and Persian identifiers, many mixed with Latin text, with 0
  refused. VT-14 is `[FROZEN]`, so from `1.0.0` changing the refused set is a
  major release. The docs said the constructors refuse "the seven explicit
  bidirectional formatting controls". The ranges they name, U+202A–U+202E and
  U+2066–U+2069, hold nine, and the check has always refused all nine. The docs
  now say nine
  ([ADR-0089](.kb/decisions/0089-vt-14-is-frozen-and-the-bidi-count-is-nine.md)).
- **Six dependency lower bounds are raised to versions that actually build**
  (#90). No upper bound moved and no major changed, and every version in the
  committed `Cargo.lock` already met the new floors, so a build from the lockfile
  is unchanged. What changes is what `cargo update -Z direct-minimal-versions`
  may hand you. A new CI job, `minimal dependency versions`, now resolves every
  published crate's direct dependencies at their lowest versions. Its first run
  was red at once: `happenstance` asked for `serde_json`'s `std` feature, which
  `1.0.0`, the old floor, does not have. The floors that turned it green:
  - `serde_json` `1` → `1.0.140` (`happenstance`, `happenstance-neon`). `std`
    first appears in `1.0.45`, and `worker 0.8.5` requires `^1.0.140`, so
    nothing lower resolves beside `happenstance-cloudflare`.
  - `serde` `1` → `1.0.194` (`happenstance`, `happenstance-core`,
    `happenstance-neon`). `serde_json 1.0.140` requires it.
  - `futures-core` `0.3` → `0.3.31` (all seven). `worker`'s `futures-channel
    0.3.31` requires it.
  - `ciborium` `0.2` → `0.2.1` (`happenstance`, `cbor` feature). `0.2.0` has no
    crate-root `into_writer` or `from_reader`, which the codec calls.
  - `tokio` `1` → `1.38` (`happenstance-sqlite`, `happenstance-postgres`).
    `sqlx` reaches `tokio-stream 0.1.18`, which declares `tokio 1.15` but calls
    `Receiver::max_capacity`, which arrived in `1.38`. `1.28` and `1.37` were
    tried and fail.
  - `sqlx` `0.8` → `0.8.5` (`happenstance-postgres`). The adapter calls
    `Pool::begin_with`, which first shipped in `0.8.4`, and `0.8.4` is yanked.

### Fixed

- **`happenstance-sqlite`: opening one fresh file from several connections at
  once no longer fails with `database is locked`** (#238). Converting a new file
  to WAL asks SQLite to upgrade a read lock to a write lock, and SQLite refuses
  that upgrade at once rather than waiting in the busy handler. The adapter
  retried up to 64 times with no pause, which can end before the connection
  doing the conversion has finished writing its journal. On Windows CI, three of
  four concurrent `SqliteEventStore::open` calls failed this way. The retry now waits:
  pauses start at 1 ms, double up to 25 ms, and stop once the busy timeout's
  fifteen seconds
  ([ADR-0065](.kb/decisions/0065-adr-0022-s11-busy-timeout-is-fifteen-seconds.md))
  are spent, with an attempt ceiling as a backstop. A connection that is really
  stuck is still reported, with SQLite's own busy error, after about fifteen
  seconds. Opening a file that is already in WAL does not pause at all.

## [0.4.0] — 2026-10-11

### Changed

- **BREAKING (`happenstance-neon`, `projection-store` feature): `NeonWriteBatch::push`
  takes `&'static str` and its values, the free-form spelling moved to
  `push_raw_sql`, and `statements` is private.** A statement written in source goes
  through `push(sql, params)`; one whose shape is computed goes through
  `push_raw_sql(SqlStatement)`, whose name is the warning. `#[non_exhaustive]` does
  not stop `batch.statements.push(…)` on a batch the caller holds, so the field had
  to go private for the narrowing to mean anything; read it through `statements()`.
  To migrate: `batch.push(SqlStatement::with_params("…", v))` becomes
  `batch.push("…", v)`; a `format!`-built statement becomes
  `batch.push_raw_sql(SqlStatement::with_params(format!(…), v))`; a read of
  `batch.statements` becomes `batch.statements()` (`.to_vec()` for an owned
  copy), and a write through it becomes `push_raw_sql`. `SqlStatement` is unchanged. The release is the
  owner's phase 17 default; ADR-0084, proposed in PR #44, records the seam.

- **`happenstance-postgres` (`projection-store` feature): a projection statement
  whose value count is not the highest `$n` its text uses is refused before it is
  sent.** The buffered `PostgresProjectionBatch` counts every queued statement at
  `commit` and `reset`, before the transaction opens, and refuses a mismatch in
  either direction as `CommitError::Store` / `ResetError::Store` carrying
  `PostgresProjectionStoreError::ParameterCount { statement, declared, supplied }`;
  neither the read model nor the checkpoint moves. The live `LivePostgresBatch`
  refuses at `execute` and `execute_raw_sql`, sends nothing, and then answers every
  later `execute`, and `commit` and `reset`, with `Poisoned`, so it can only be
  rolled back. Before this, the server alone refused only too few values: a
  surplus value was accepted on a connection preparing the text for the first
  time and committed, and the statement that connection cached then refused later
  correct calls of the same text. The count skips quoted strings, quoted
  identifiers, dollar-quoted bodies and nested comments, and a test checks it
  against the server's own. To migrate: nothing, for a statement with the right
  count; a statement that relied on a surplus value now fails, so drop the extra
  value. Recorded by
  [ADR-0084](.kb/decisions/0084-the-projection-batch-sql-seam-is-final.md) and
  landed before `0.4.0` by the owner's decision `wi-7e9a97`, which `wi-f267f3`
  confirms.

- **BREAKING (`happenstance-neon`): `SqlTransport` has a second required method,
  `reads_settled`, and `NeonEventStore::append` waits on it.** It resolves once
  every read-only request the transport dispatched before the call has been
  answered or has failed; `append` awaits it once, before its first attempt, so
  no write leaves while an earlier read on the same transport is unanswered. That
  is how this adapter meets ES-11 and ES-12, which it failed intermittently up to
  `0.3.2`: an answer follows execution, so the read's snapshot precedes the
  append's commit. There is deliberately no default, because a default that
  resolved at once would compile in every transport and leave the ordering
  silently unmet. **To migrate a transport:** hold a `ReadLedger`, call
  `dispatch()` for every request whose `SqlRequest::read_only` is set **before**
  `round_trip` returns, move the `ReadTicket` to whatever observes the answer (a
  spawned task on the host, a `fetch` promise's callback on `wasm32`), and return
  `self.ledger.settled()` from `reads_settled`. Settlement must be driven by the
  transport and never by polling `round_trip`'s future, or an `append` behind a
  read polled once and set aside deadlocks. A transport that never dispatches
  anything returns `core::future::ready(())`, as `NullTransport` does. An append
  with no read in flight does not wait; one that does waits up to one read round
  trip. The ordering domain is one transport value: two transports with separate
  ledgers are not ordered against each other, which is the stated limit of the
  claim. ES-11 and ES-12 are `[FROZEN]` from this release (ADR-0087, accepted
  2026-10-08, superseding ADR-0061).

- **BREAKING (`happenstance-core`, `happenstance`): `ProjectionId::new` returns
  `Result<ProjectionId, InvalidProjectionId>`.** It refuses an empty id, one
  longer than 255 bytes (`MAX_PROJECTION_ID_LEN`), one containing a control
  character (Unicode `Cc`) or a bidirectional formatting control, and one
  beginning with `happenstance/` or `sync/`, compared as exact bytes: `Sync/x`
  and `syncope` are still valid. An accepted id is kept byte for byte. `sync/`
  is the replication watermark's (SY-31), built only by the new
  `ProjectionId::sync_watermark`; `happenstance/` is held for ids this library
  may mint later. There is no infallible conversion from a string any more.
  To migrate, add `?`, or write a literal id as a free `const` built by
  `ProjectionId::from_static`, which the compiler validates
  ([ADR-0082](.kb/decisions/0082-projection-id-is-validated-and-sync-is-reserved.md),
  VT-35).

  **A checkpoint row written at 0.3.x under an id that is now invalid can no
  longer be named.** It stays in the table, unreachable: no conformant code path
  reads or resets it, and a runner using a valid id starts that projection from
  `NeverRun`. If you have one, rename it in SQL before upgrading, with
  `UPDATE projection_checkpoint SET projection_id = '<new>' WHERE projection_id
  = '<old>'`. On Neon the checkpoint table is configurable and every statement
  is schema-qualified (`NeonConfig`'s `schema` and `checkpoint_table`,
  `"public"."projection_checkpoint"` by default;
  `crates/happenstance-neon/src/config.rs:98`), so name the table your
  `NeonConfig` names. Postgres and Neon could never store an id containing NUL in
  any case: their `text` column refused it at `commit`.

- **`happenstance-sqlite`'s busy timeout is 15 s, was 5 s.**
  `connection::BUSY_TIMEOUT_MS` moves on measurement, superseding
  [ADR-0022](references/adr/0022-append-condition-strategy.md) §11 in part.
  §11 rested the old value on *"`busy = 0` in every row of the 64-contender
  table"*, and that premise is falsified: `experiments/busy-timeout-margin`
  recorded `busy > 0` at the shipped `CONTENDERS = 64` in one launch of seven,
  with a margin of 1.31x–1.38x and every wait figure a lower bound.

  Nothing was unsound — `committed` is correct in every row, so what failed is
  **liveness**, arriving as a red concurrency rule telling an adapter author
  their store is wrong when it is not. Measured on the shipping adapter rather
  than on the experiment's candidate, worst case, the target goes red 7 launches
  in 8 at 5,000 ms and 0 in 16 at 15,000 ms
  (`experiments/busy-timeout-margin/results/adapter-cap-sweep.md`).

  **It costs nothing when nothing is contended**, which is what decided it: the
  handler returns the instant the lock is acquired, so the cap bounds only the
  tail. Passing runs took 4.91–5.65 s before and 4.99–5.40 s after. What it is
  paid for by is a genuinely stuck writer, which now takes 15 s rather than 5 s
  to report — rare, and it still ends in a red rule rather than a hang, because
  the cap stays finite. CF-33 forbids the suite a watchdog, so an unbounded
  handler remains rejected and this stays the only liveness bound in the system.

  It does **not** fix the underlying conflation, and no value of this constant
  could. What fixed it is the channel: a `BEGIN IMMEDIATE` that outlasts the
  timeout is now `AppendError::Busy`, which the concurrency family accepts under
  its floors (the adapter entry below, and
  [ADR-0077](.kb/decisions/0077-appenderror-busy.md), which closed
  `.kb/open-questions/no-fixture-tolerance-for-transient-contention.md`).

- **`happenstance-sqlite`'s `append` shares its row writer with replication
  ingest, and behaves as it did.** The one `INSERT` it prepares now carries
  `ON CONFLICT (origin_store, origin_position) DO NOTHING`. An appended row
  binds its origin `NULL`, which SQLite's `UNIQUE` treats as distinct, so the
  clause cannot fire for it: every row lands and is stamped exactly as before,
  and the conformance suite, the concurrency family and both query-plan
  assertions pass unchanged. It is there because the same writer now takes a
  row carrying another store's identity, which is how
  [ADR-0073](.kb/decisions/0073-the-foreign-identity-write-path-is-the-adapters.md)
  settles that `happenstance-core` needs no foreign-identity write path. The
  ingest half is test-only until `happenstance-sync` publishes.

- **`happenstance-cloudflare`, `happenstance-postgres` and `happenstance-neon`
  publish without a `happenstance-testkit` dev-dependency in their manifests**,
  as `happenstance-sqlite` and `happenstance` already did. The workspace's
  entry for the testkit no longer carries a version
  ([ADR-0057](.kb/decisions/0057-the-testkit-version-key-is-dropped.md)), and
  Cargo strips a versionless dev-dependency from the packaged manifest, so an
  adapter no longer has to wait for a testkit release before it can publish.
  Nothing a consumer builds changes. `cargo xtask package-check` now refuses a
  publishable crate whose testkit dev-dependency carries a version, whether
  written on the line or inherited from the root.

- **BREAKING (`happenstance-testkit`): the conformance emitters are public API,
  and lose their `__` prefix to say so.** CF-23 requires an adapter to name the
  per-test wrapper its suite runs under, and until now every name it could write
  was `#[doc(hidden)]` with a `__` prefix — Rust's declaration that an item is
  not a promise, and the marker `cargo-semver-checks` uses to skip it. They are
  now ordinary documented macros that render on docs.rs, and renaming or
  removing one is a major release of this crate
  ([ADR-0076](.kb/decisions/0076-the-cf-23-emitters-are-public-api.md), CF-41).
  **Rename every `emit =` argument**; there are no aliases:

  | Was | Is |
  |---|---|
  | `__emit_tokio`, `__emit_blocking`, `__emit_wasm` | `emit_tokio`, `emit_blocking`, `emit_wasm` |
  | `__emit_projection_tokio`, `_blocking`, `_wasm` | `emit_projection_tokio`, `_blocking`, `_wasm` |
  | `__emit_model_tokio`, `_blocking` | `emit_model_tokio`, `_blocking` |
  | `__emit_concurrency_tokio`, `_blocking` | `emit_concurrency_tokio`, `_blocking` |
  | `__emit_rule_names` | `__rule_names` (still hidden, not promised) |

  An invocation that names no emitter gets the tokio default as before and needs
  no change. `__emit_benchmark_tokio` and `__emit_benchmark_blocking` keep their
  names and stay hidden: a benchmark is not the bar (CF-34), so they are outside
  the promise, as is `__rule_names`. From here a `__` prefix means *not
  promised*, and no promised name carries one. `tests/emitter_surface.rs` pins
  the promised set against a committed list, because a rename that moves the
  definition and every in-tree caller together is invisible to a compile.
  `cargo-semver-checks` cannot report the old names' removal, since they were
  hidden, so this entry is the record of it.

- **BREAKING (`happenstance`): `commit` and `commit_with` retry a busy store,
  inside the same `Retry` bound.** An append answered
  `AppendError::Busy` (below) was returned at once as `CommandError::Append`.
  It is now retried as a violated condition is: the loop reads again, folds a
  fresh model and calls your closure again, within the bound you passed. A busy
  refusal wrote nothing, so deciding again is safe. Every other append error is
  still returned at once, and an outcome a store cannot vouch for stays
  `AppendError::Store`, which is never retried
  ([ADR-0077](.kb/decisions/0077-appenderror-busy.md), ES-43).

  **`CommandError::Exhausted`'s `source` is now `AppendError<E>`, was
  `ConditionViolated`.** It carries the last attempt's refusal whole, so an
  exhausted busy store keeps the adapter error that says why it was busy. If you
  read `source.conflicting_position`, match
  `AppendError::ConditionViolated(violation)` first. A pattern that names only
  `attempts` and `..` is unaffected.

- **BREAKING (`happenstance-testkit`): the concurrency family accepts a busy
  contender.** Until now, every racing rule failed on any answer other than a
  commit or a violated condition. A store that was only contended, one that
  timed out on a lock or ran out of serialisation retries, therefore failed
  the suite exactly as a broken one did. ES-43 gives that refusal its own
  variant, `AppendError::Busy`, and all five racing rules now read each
  contender per error: `exactly_one_of_n_contenders_commits`,
  `k_disjoint_boundaries_never_conflict`,
  `positions_are_unique_under_concurrent_appends`,
  `append_returns_the_callers_own_last_position` and
  `a_concurrent_reader_never_sees_a_partial_batch`. A `Busy` contender counts
  as neither a win nor a failure. A `Store` answer still fails every one of
  them.

  **One of the five is narrowed, not only re-spelled.**
  `k_disjoint_boundaries_never_conflict` no longer requires every
  boundary to elect a winner. A disjoint contender refused as `Busy` passes
  it, so a store that refuses commands sharing no consistency boundary, a
  global lock or an SSI false positive, is conformant to it as long as it
  reports the refusal as `Busy`. Live PostgreSQL does exactly that. The rule
  still fails a `ConditionViolated` on a boundary nothing had committed to, and
  a boundary with two winners. It is **renamed** from
  `k_disjoint_boundaries_admit_exactly_k_commits` to say what it checks: the
  owner decided independence is a promise about conflict, not liveness.

  **Each rule keeps a structural floor, so this is not a tolerance.** At least
  one contender must commit, because a store where everybody is busy has made
  no progress. A boundary with no winner must have rejected nobody, because a
  violation needs a matching event to have landed. The store must hold every
  committed batch and nothing more. No floor names a share of the contenders,
  which CF-34 forbids, and `CONTENDERS` stays 64. Every named wrong
  implementation the five rules rejected is still rejected at the same
  assertion. `exactly_one_of_n_contenders_commits` now makes that check as two
  assertions, at most one winner and at least one, so the two opposite defects
  have two messages. Changing what a rule accepts is a major release of this
  crate under CF-31, so the change is marked here
  ([ADR-0077](.kb/decisions/0077-appenderror-busy.md)).

- **BREAKING (`happenstance-sqlite`, `happenstance-postgres`,
  `happenstance-neon`): a busy refusal arrives as `AppendError::Busy`, was
  `AppendError::Store`.** Each adapter moves exactly the refusal it can vouch
  wrote nothing, and nothing else:

  - `happenstance-sqlite`: a `SQLITE_BUSY` or `SQLITE_LOCKED` from
    `BEGIN IMMEDIATE`, once the 15 s busy timeout has run out. No statement of
    the append has run at that point. A busy code raised after the write lock
    was taken stays `Store`.
  - `happenstance-postgres`: the last `40001` of a conditional append that
    outlived the adapter's eight-attempt retry budget. The server aborts each
    attempt whole. A deadlock (`40P01`) is not retried and stays `Store`, and so
    does a connection lost around `COMMIT`.
  - `happenstance-neon`: the last `40001` after `SERIALISATION_ATTEMPTS`. Only
    an *answer* from the endpoint can be `Busy`; a round trip that got none is
    `NeonError::Transport`, may have committed, and stays `Store`. That rests
    on an obligation `SqlTransport::round_trip` now states under `# Retries`:
    an implementor MUST NOT transparently re-send a request that may have
    reached the endpoint, and retries only when the earlier send provably
    never left the process. A transport that re-sent after a lost response
    must now surface its error instead, or an append that landed could be
    reported as `Busy`.

  `happenstance-cloudflare` is unchanged and documents why: a Durable Object is
  a single-threaded actor with no second writer to be busy behind, so it never
  reports `Busy`.

  **This compiles unchanged and stops matching.** A caller who wrote
  `Err(AppendError::Store(e)) if e.is_serialization_failure()` (Neon),
  the `sqlx` `40001` check on `PostgresEventStoreError::Driver` (Postgres), or a
  match on `SqliteEventStoreError::Sqlite` carrying `DatabaseBusy` (SQLite) no
  longer sees those refusals there. Match `AppendError::Busy(_)`, or ask
  `is_busy()`, which is the same question for every adapter. The payload is the
  same adapter error it was. `happenstance`'s command loop now retries these
  inside its `Retry` bound, per the entry above
  ([ADR-0077](.kb/decisions/0077-appenderror-busy.md), ES-43).

- **BREAKING, behaviour only (`happenstance-sqlite`, `happenstance-postgres`):
  a store runs its work on the runtime it is called on, and the runtime it was
  built on is the fallback.** *Pending the acceptance of
  [ADR-0081](.kb/decisions/0081-a-store-hops-onto-the-runtime-it-is-called-on.md),
  which is proposed; this entry leaves with the change if it is declined.*
  Both stores in `happenstance-sqlite` and `PostgresEventStore` capture a tokio
  `Handle` at construction, and used to prefer it at every use. A store that
  outlived the runtime it was built in — a `static` initialised inside the first
  `#[tokio::test]` is the usual shape — sent its work to that dead runtime, and
  tokio cancelled it unrun:

  - `happenstance-sqlite`: a `read` yielded one
    `Err(SqliteEventStoreError::Worker(JoinError::Cancelled))` and ended, and
    every `SqliteProjectionStore` method failed the same way. `append` and `head`
    were unaffected, because they run inline.
  - `happenstance-postgres`: every `PostgresEventStore` operation failed as
    `Worker(JoinError::Cancelled)`, and with the capturing runtime alive but
    undriven, a read hung until that runtime was dropped.

  Each now prefers `Handle::try_current()` and falls back to the captured
  handle only when the caller is on no runtime, which is what keeps the
  concurrency family's bare-thread contenders working. `NoRuntime` keeps its
  meaning: no runtime at construction and none at use. **No signature changes**,
  so this compiles unchanged; what changes is which runtime runs a store's work.
  A caller that relied on a store's work staying on the runtime it was built in,
  while calling it from another, no longer gets that. On `happenstance-postgres`
  the calling runtime now needs tokio's timer, so build it with `enable_all`:
  `sqlx` acquires every connection under `tokio::time::timeout`, and a call from
  a runtime without a timer, which used to run on the captured runtime, now
  fails as `Worker(JoinError::Panic)`. Opening a new connection needs I/O too.

  **Not fixed by this, on `happenstance-postgres`:** a pooled `sqlx` connection
  opened on a runtime that has since been dropped is not seen as broken, and a
  query on it ends in `PoolTimedOut` or does not finish. Open a `PgPool`, and
  call the stores, on runtimes that live at least as long as the pool. ADR-0081
  measures both (`tests/runtime_seam.rs`); `PostgresEventStore::new` says so.

- **`happenstance-cloudflare` evaluates any query inside a real Durable Object.**
  `workerd` sets four statement limits on every database it opens: 5 compound
  `SELECT` terms, 100 bound parameters, 100,000-byte statements and an
  expression depth of 100. The adapter's widths were SQLite's defaults, so on a
  real object it served at most 5 query items, against VT-23's floor of 128, and
  at most 45 tags in one item. The `workerd` CI job measured this on two
  `workerd` releases and a deployed object
  ([ADR-0079](.kb/decisions/0079-a-query-item-binds-a-constant-number-of-parameters.md)).

  - **An item binds a constant number of parameters.** Its tags and its types
    each travel as one JSON array, unpacked by `json_each(?)`, so an item binds
    0 to 3 parameters by its shape and its SQL text does not grow with its
    width. Two or more tags match by `GROUP BY position HAVING count(*) = n`,
    which is superset matching because `event_tag`'s key is `(tag, position)`.
    One tag renders the SQL it always did. Matching is unchanged, and a tag's
    text is matched byte-exactly, quotes and backslashes included.
  - **`MAX_QUERY_ARMS_PER_STATEMENT` is 5, was 400**, `workerd`'s compound wall
    exactly. **`MAX_QUERY_PARAMETERS_PER_STATEMENT` is 90, was 30,000**: the
    100-parameter wall less the read wrapper's 5, held there by a compile-time
    assertion. They are no longer `happenstance-sqlite`'s numbers, and need not
    be.
  - **`planned_statement_count` keeps its signature and its meaning and returns
    different numbers.** A query of *n* items is now `n.div_ceil(5)` statements:
    128 one-tag items are 26, where they were 1. Five items or fewer, which is
    every scenario model this workspace has walked, are still one. No semver
    tool sees a changed value, so the `0.4.0` trace table, owed before release,
    will carry a hand row for it.
  - **The per-item wall moved.** One item is still never split. What can refuse
    it now is one JSON parameter longer than SQLite's length limit: 8,527 tags
    of the maximum 255 bytes under `workerd` 1.20260815.1, where 46 tags of any
    length were refused before. The store accepts 1,024 tags on an event.
  - **The test shim enforces the same four limits.** `DurableObjectHost` opens
    `node:sqlite` with them and panics on a Node that ignores the option, so
    running the wasm32 tests now needs Node 24: Node 22's `node:sqlite` has no
    `limits`. VT-23's rule plans 26 statements on the shim too, so the gate now
    exercises the multi-statement merge.

### Added

- **`happenstance-postgres`: `PostgresProjectionStoreError::ParameterCount` and
  `PostgresProjectionStoreError::Poisoned`**, two variants on the
  `#[non_exhaustive]` enum, for the parameter-count refusal under *Changed*.
  `ParameterCount` is itself `#[non_exhaustive]`: match it with `..`.

- **`happenstance-neon`: `ReadLedger`, `ReadTicket` and `ReadsSettled`**, in
  `happenstance_neon::transport` and re-exported from the crate root: the
  bookkeeping a transport needs for `SqlTransport::reads_settled`.
  `ReadLedger::dispatch` registers a read and returns a `ReadTicket`, whose drop
  (or `settle()`) settles it; `ReadLedger::settled` returns a `ReadsSettled`
  future that waits only for reads dispatched before it was created, so later
  reads cannot starve an append. A `std::sync::Mutex` and a table of wakers, with
  no executor, timer or runtime, so it works unchanged on
  `wasm32-unknown-unknown`; clones share one ledger, and one ledger is one
  ordering domain (ADR-0087).

- **`happenstance-core`: `ProjectionId` validates, and has the surface its
  siblings have.** `ProjectionId::from_static`, a `const fn` that enforces
  exactly what `new` does and is a compile error at a free `const`;
  `ProjectionId::sync_watermark(StoreId)`, the only constructor of a `sync/` id,
  rendering `sync/` and the peer's 32 lowercase hex digits;
  `MAX_PROJECTION_ID_LEN`; `InvalidProjectionId`, `#[non_exhaustive]`; and
  `TryFrom<&str>`, `TryFrom<String>`, `FromStr`, `AsRef<str>` and
  `Borrow<str>` for `ProjectionId`, so a map keyed by it is probed by `&str`.
  `happenstance` re-exports `InvalidProjectionId` and `MAX_PROJECTION_ID_LEN`
  ([ADR-0082](.kb/decisions/0082-projection-id-is-validated-and-sync-is-reserved.md),
  VT-35).

- **`happenstance-testkit`: `projection_ids_round_trip_by_bytes`, the
  projection family's eighteenth rule** (PS-39). A store must key a checkpoint
  on the id's exact bytes: it commits seven pairs of ids that are distinct by
  bytes and equal under one lossy key mapping each (case, a 255-byte id cut at
  64 bytes, a `latin1` column (two pairs), an identifier-safe slug, a trailing
  space, and canonical equivalence), reads every checkpoint back through a fresh handle,
  and resets one of each pair without moving the other. **A new rule can turn a
  passing adapter red** (CF-32): an adapter whose checkpoint key column folds
  case, truncates, trims, normalises or cannot hold UTF-8 fails it. Run
  your suite before upgrading. `happenstance-sqlite` and both
  `happenstance-postgres` stores pass it unchanged, and the Postgres and Neon
  migrations' comment, *"the contract validates the identifier"*, is now true.

- **`happenstance-cloudflare`: several logs in one Durable Object.**
  `CloudflareEventStore::namespaced(sql, &namespace)` keeps a log in its own
  tables, `{namespace}_event`, `{namespace}_event_tag` and
  `{namespace}_store_meta`, beside the unprefixed log `new` keeps. Two stores
  under different namespaces share nothing: not a row, not the position
  sequence, and not the incarnation, so an `EventId` minted in one is never a
  member of another. `TableNamespace::new` validates the name, because it is
  spliced into SQL as part of an identifier: lowercase ASCII letters, digits
  and `_`, a letter first, at most 64 bytes, and not beginning `sqlite`.
  `InvalidTableNamespace` names the rule a string breaks. `new` renders exactly
  the statements it always has. It exists first for the `workerd` harness,
  whose rules open two isolated stores inside one object, and it is a feature
  rather than a test hook so that the harness runs the store a consumer builds.
  From `1.0` it is a promise.

- **`happenstance-testkit`: `a_busy_append_left_nothing_behind`, the
  concurrency family's sixth rule.** It holds ES-43's no-effect half: an
  append answered `AppendError::Busy` left nothing in the store. It races
  `CONTENDERS` appends, each carrying a tag only it writes, reads back the tag
  of every contender that was told `Busy`, and requires that nothing is found.
  Committed contenders must read back whole, so a store whose reads return
  nothing cannot pass by answering `Busy`. The defect it rejects is
  `BusyAfterWriteStore`: it commits the batch and then answers `Busy`. That is
  what an adapter does when a deadline around its append fires after `COMMIT`
  was sent, or when it reclassifies every `SQLITE_BUSY` without asking whether
  the rows were already written. A caller that believes the answer runs the
  command again, and an unconditional append lands twice. The rule observes the
  `Busy` answers a store happens to give, because no portable way exists to
  force one. Against a store that never reports `Busy` it passes on its anchor,
  which is what ES-43 asks. Its deterministic arm is
  `tests/contended_store_instruments.rs`, which uses `contend_next` to make the
  refusals certain. An adapter crate that invokes
  `event_store_concurrency_conformance!` runs it with no change to the
  invocation.

- **`happenstance-core`: `AppendError::Busy(E)` and `AppendError::is_busy()`.**
  A store refused the append for a transient reason, before the batch took any
  effect: nothing was written, and re-running the decision is safe. `SQLITE_BUSY`
  after a busy timeout and a serialisation failure after an adapter's retry
  budget are different driver errors with that one meaning, and until now they
  reached a caller as `AppendError::Store`, the same value as a store that had
  broken. An outcome a store cannot vouch for — a lost commit acknowledgement, a
  connection dropped after `COMMIT` — stays `Store`, because it may have
  written. The payload is the adapter's own error, as in `Store`. `map_store`
  maps it and keeps the variant. `AppendError` is `#[non_exhaustive]`, so the
  variant is additive at the type level
  ([ADR-0077](.kb/decisions/0077-appenderror-busy.md), ES-43).

- **`happenstance-testkit` can produce a *busy* store**, which nothing in this
  workspace could before. `FaultyStore::contend_next(n)` and its `Send` sibling
  refuse the next `n` appends as
  `AppendError::Busy(FaultyStoreError::Contended)` — a **transient** refusal,
  spent once consumed, that never reaches the inner store, so it keeps every
  promise `Busy` makes. `FaultyStoreError` gains the `Contended` variant; it is
  `#[non_exhaustive]`, so that is additive rather than breaking. Built first on
  the `AppendError::Store` channel, it moved to `Busy` in the same release that
  added the variant, before either shipped
  ([ADR-0077](.kb/decisions/0077-appenderror-busy.md)).

  It exists because the suite has a blind spot that stopped being hypothetical.
  `experiments/busy-timeout-margin` recorded `busy > 0` at the shipped
  `CONTENDERS = 64` — the first nonzero busy count in this tree, and
  [ADR-0022](references/adr/0022-append-condition-strategy.md) §11's own re-open
  condition firing. CF-33 is `[FROZEN]` and denies a conformance rule a clock,
  so a store that is *momentarily contended* and one that is *wrong* arrive as
  the same failed attempt. Both remedies the open questions weigh were blocked
  on an instrument that could produce the first, and this is that instrument.

  `tests/contended_store_instruments.rs` drives it. It was written to pin the
  behaviour of the time: two concurrency rules rejected a store that was merely
  busy, each on a different assertion. That question has since been decided
  (ADR-0077), and the file now pins the opposite. Every rule of the concurrency
  family must pass against a store armed this way, and must fail when every
  contender is refused. The entry above, under Changed, on the concurrency
  rules records the change.

- **Point `happenstance-neon`'s projection store at a primary endpoint, never a
  read replica.** This is documentation only, and nothing in the code changed.
  `ProjectionStore::checkpoint` now states PS-38's obligation in
  `happenstance-core`, marked provisional: the checkpoint reflects every commit
  the store has acknowledged, through any handle onto it, and an adapter over
  replicated storage answers from the primary. If PS-38's falsifier fires, the
  obligation narrows to reads through the same handle. `happenstance-neon`'s README and `NeonProjectionStore::new` say what
  that means for an operator. A read replica can lag its primary, so a runner
  resuming from its checkpoint re-applies events it already committed. No
  conformance rule can see this, because the suite runs against one endpoint
  ([ADR-0075](.kb/decisions/0075-the-projection-ports-1-0-clauses.md), PS-38).

- **`EventStore::append` keeps taking a borrowed batch, `&[Event]`, and that is
  now a promise.** No API changed. ES-17 was provisional on one measurement:
  whether taking `Vec<Event>` instead would make an append materially cheaper.
  That measurement has now been taken on `happenstance-cloudflare`, the one
  adapter that copies each payload into a row value it owns. At a batch of 128,
  with 1 to 64 tags and payloads up to 16 KiB, owning the batch saved two heap
  allocations per event and no time that could be told from noise. A caller
  that resends the same batch after a refusal would instead have paid a clone
  on every attempt. ES-17 is `[FROZEN]`, so from `1.0.0` changing it is a major
  release ([ADR-0080](.kb/decisions/0080-append-keeps-a-borrowed-batch.md)).

### Removed

- **BREAKING (`happenstance-core`): the empty `unstable-projection` feature is
  gone.** It gated the `ProjectionStore` port from `0.2.0` until
  [ADR-0063](.kb/decisions/0063-the-projection-port-is-frozen.md) lifted the
  gate at `0.3.0`, and has turned nothing on since. It stayed declared only so
  that a `0.2.0` manifest naming it kept resolving, because removing a feature
  is a breaking change; this is the break
  [ADR-0066](.kb/decisions/0066-what-1-0-promises.md) §5 scheduled for it.
  **If your manifest names `happenstance-core/unstable-projection` or puts
  `"unstable-projection"` in `happenstance-core`'s `features`, delete it** —
  Cargo now refuses to resolve it, and nothing you use changes when it goes.
  `happenstance`'s own `unstable-projection`, which gates the typed projection
  runner, is untouched.

- **BREAKING (`happenstance-postgres`): the `naive-arm` feature is gone, and
  `PostgresEventStore::new_naive` with it from every feature-selected build.**
  The constructor builds this adapter with its visibility frontier removed —
  the naive `nextval()` store ES-10 rejects — and exists only as the negative
  control that shows `happenstance-postgres`'s visibility rule can fail. As a
  feature any manifest could turn it on, and docs.rs, which builds every
  feature, rendered it. It now sits behind a rustc cfg,
  `--cfg happenstance_naive_arm`, which no manifest can set: build with
  `RUSTFLAGS="-D warnings --cfg happenstance_naive_arm"` to reach it. It is not
  API, and nothing under that cfg is covered by semver. CI's live-postgres job
  runs both targets that use it, `tests/rule_controls.rs` and
  `tests/naive_arm_probe.rs`, which until now were run by hand at a release. It
  requires each named test to have run, so a build that lost the cfg cannot
  pass empty. The same job also runs clippy under the cfg, because the gate's
  `--all-features` clippy no longer reaches these items.

- **BREAKING (`happenstance-neon`, `event-store` feature): `ProbeThenWriteStore`
  is gone from the public API**, at `happenstance_neon::ProbeThenWriteStore` and
  at `happenstance_neon::event_store::ProbeThenWriteStore`. It is the append
  that probes and writes in two round trips, which this endpoint runs as two
  transactions with nothing joining them: a store that loses updates by design,
  kept as the compiling call site the crate's documentation argues from. Being
  `pub`, with a constructor and an `EventStore` impl, it was one import away from
  production. It is now compiled only for the crate's own unit tests, and its
  source and rustdoc stay where the crate documentation points. **If you named
  it, use `NeonEventStore`**, whose append is the same two statements in one
  request on one `SERIALIZABLE` snapshot; nothing else in this workspace built
  it. The owner chose test-only over a feature gate,
  `#[doc(hidden)]` and a move to the testkit (`wi-17ec03`, #78).

- **`happenstance-ladybug` is retired** ([ADR-0078](.kb/decisions/0078-happenstance-ladybug-is-retired.md)).
  Informational only: the crate was never published, so no manifest can name a
  version of it. The owner abandoned it at phase 17. It is excluded from the
  workspace and its directory is kept as a frozen record, because its files are
  cited by line. `lbug` and its build graph leave `Cargo.lock`, and the gate's two
  Ladybug steps and the `ladybug-configured` subcommand are gone. The `0.0.0`
  name reservation on crates.io stands and is not yanked.

### Fixed

- **`happenstance`'s crate page builds on its default features again** (#91).
  It linked to `Projection::apply`, which exists only under
  `unstable-projection`, so `cargo doc -p happenstance` with `-D warnings` failed
  on the feature set `cargo add happenstance` gives. The link is now a code span
  (#216, from Jah-yee). A fourth gate step, `documentation (default features,
  happenstance)`, builds that configuration so the blind spot cannot reopen: the
  workspace doc step uses `--all-features`, where every gate is open, and the
  existing default-features step covers `happenstance-core` only.


### `0.4.0` trace

Every break `0.4.0` carries, each with the decision that caused it. Drafted
2026-10-07 against `main` at `4278816` from `cargo semver-checks check-release
--workspace --baseline-version 0.3.2 --release-type minor` (cargo-semver-checks
0.51.0: 202 checks per crate). Four crates reported no break: `happenstance`,
`happenstance-core`, `happenstance-sqlite` and `happenstance-cloudflare`; three
reported six, listed below as **tool** rows, and a run of the same command on
`happenstance-neon` alone, on lane L8's tree, added a seventh (T7), and the same
run on #78's tree an eighth (T8). "No break" is the tool's verdict on
`main` before lane L10, not this table's: all four carry hand rows below, and
`happenstance-core` and `happenstance` gained L10's (H8, H9) after the run. The **hand** rows are breaks the tool
cannot see, found by reading every BREAKING entry above against the tool's output. A row whose decision is still `proposed` is listed under *Pending* and
is not part of `0.4.0` until the owner accepts it.

**Re-run for the release on 2026-10-11** against `main` at `97f0f36`, with the
same command and tool version. It reported eight lints across three crates,
and each one is a T row below: T1–T3, T7 and T8 on `happenstance-neon`, T4 and T5
on `happenstance-postgres`, and T6 on `happenstance-testkit`. `happenstance`,
`happenstance-core`, `happenstance-sqlite` and `happenstance-cloudflare` again
reported none. H13 was added on the same pass. It was raised in #222 and is the
ES-43 twin of H10.

| # | Crate | Break | Source | Decided by | Entry above |
|---|---|---|---|---|---|
| T1 | `happenstance-neon` | `NeonWriteBatch::push` takes 2 parameters, was 1 (`method_parameter_count_changed`) | tool | the owner's phase 17 default (Neon's narrowing rides `0.4.0`); #49 | Changed |
| T2 | `happenstance-neon` | `NeonWriteBatch::statements` is no longer a public field (`struct_pub_field_missing`) | tool | as T1 | Changed |
| T3 | `happenstance-neon` | the same field, reported as hidden (`struct_pub_field_now_doc_hidden`) | tool | as T1; one change, reported twice | Changed |
| T4 | `happenstance-postgres` | the `naive-arm` feature is gone (`feature_missing`) | tool | phase 17 lane L4, the `naive-arm` item | Removed |
| T5 | `happenstance-postgres` | `PostgresEventStore::new_naive` is gone from every feature-selected build (`inherent_method_missing`) | tool | as T4 | Removed |
| T6 | `happenstance-testkit` | `k_disjoint_boundaries_admit_exactly_k_commits` renamed `k_disjoint_boundaries_never_conflict` (`function_missing`); the rule also changed what it accepts: a contender refused as busy no longer fails it (behaviour, which the tool cannot see) | tool and hand | [ADR-0077](.kb/decisions/0077-appenderror-busy.md) | Changed |
| T7 | `happenstance-neon` | `SqlTransport` gains the required method `reads_settled` (`trait_method_added`); `append` also waits on it, which the tool cannot see (behaviour) | tool and hand | ADR-0087, accepted 2026-10-08 (#51) | Changed |
| T8 | `happenstance-neon` | `ProbeThenWriteStore` is gone at the crate root and at `event_store::ProbeThenWriteStore` (`struct_missing`, reported once per path) | tool | [`wi-17ec03`](.kb/decisions/wi-17ec03-how-does-happenstance-neon-stop-exporting.md), #78 | Removed |
| H1 | `happenstance-core` | the empty `unstable-projection` feature is removed; the tool passes over `unstable-*` features | hand | [ADR-0063](.kb/decisions/0063-the-projection-port-is-frozen.md), ADR-0066 | Removed |
| H2 | `happenstance-testkit` | the `#[doc(hidden)]` conformance emitters are renamed and promised; the tool skips hidden items | hand | [ADR-0076](.kb/decisions/0076-the-cf-23-emitters-are-public-api.md) | Changed |
| H3 | `happenstance-cloudflare` | `planned_statement_count` returns different values for the same query (`n.div_ceil(5)`); signature unchanged | hand | [ADR-0079](.kb/decisions/0079-a-query-item-binds-a-constant-number-of-parameters.md) | Changed |
| H4 | `happenstance-sqlite`, `happenstance-postgres`, `happenstance-neon` | a busy refusal arrives as `AppendError::Busy`, was `AppendError::Store` (behaviour) | hand | ADR-0077 | Changed |
| H5 | `happenstance` | `commit` and `commit_with` retry a busy store (behaviour) | hand | ADR-0077 | Changed |
| H6 | `happenstance-sqlite` | the busy timeout is 15 s, was 5 s (behaviour) | hand | ADR-0065 | Changed |
| H7 | `happenstance` | `CommandError::Exhausted`'s `source` field is `AppendError<E>`, was `ConditionViolated`; cargo-semver-checks has no lint for a changed field type | hand | ADR-0077 | Changed |
| H8 | `happenstance-core` | `ProjectionId::new` returns `Result<ProjectionId, InvalidProjectionId>`, was `ProjectionId`, and refuses the ADR-0015 set and the reserved prefixes; there is no `From<&str>` or `From<String>` to migrate through | hand (L10 postdates the tool run) | [ADR-0082](.kb/decisions/0082-projection-id-is-validated-and-sync-is-reserved.md) | Changed |
| H9 | `happenstance` | the same `ProjectionId::new`, through the facade's re-export | hand, as H8 | ADR-0082 | Changed |
| H11 | `happenstance-sqlite`, `happenstance-postgres` | a store runs on the runtime it is called on, preferring `Handle::try_current()` over the handle it captured (behaviour) | hand | [ADR-0081](.kb/decisions/0081-a-store-hops-onto-the-runtime-it-is-called-on.md) | Changed |
| H10 | `happenstance-testkit` | a new conformance rule, `projection_ids_round_trip_by_bytes` (PS-39), which an adapter that keys a checkpoint lossily now fails (behaviour; CF-32) | hand | ADR-0082 | Added |
| H12 | `happenstance-postgres` | a projection statement whose value count is not the highest `$n` in its text is refused before it is sent: at `commit`/`reset` (buffered) and at `execute` (live, which then cannot commit); a surplus value could commit before (behaviour) | hand | [ADR-0084](.kb/decisions/0084-the-projection-batch-sql-seam-is-final.md), accepted 2026-10-08; landed before `0.4.0` by `wi-7e9a97` (confirmed by `wi-f267f3`) | Changed |
| H13 | `happenstance-testkit` | a new conformance rule, `a_busy_append_left_nothing_behind` (ES-43), which an adapter that answers `Busy` after its batch was written now fails (behaviour; CF-32) | hand | [ADR-0077](.kb/decisions/0077-appenderror-busy.md) | Added |

**Not a break, recorded so the absence is a decision:** `EventStore::append`
keeps `&[Event]` ([ADR-0080](.kb/decisions/0080-append-keeps-a-borrowed-batch.md));
`AppendError::Busy` is an added variant on a `#[non_exhaustive]` enum (Added);
so are `PostgresProjectionStoreError::ParameterCount` and `::Poisoned` (Added).

**Pending:** none. ADR-0084's Postgres count check joined as H12.

Every tool row and every hand row has a decision, and no break was found without
one. The upgrade guide, [`docs/upgrading-to-0-4.md`](docs/upgrading-to-0-4.md), walks every row by crate.

## [0.3.2] — 2026-09-20

A dependency-advisory release. [RUSTSEC-2026-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285)
turned this repository's gate red on `rustls 0.23.43`, and `Cargo.lock` now
carries `0.23.45`. **No consumer of these crates was exposed**, and the release
exists so that the number can say so rather than because anything that ships
moved.

### Security

- **`rustls` moves `0.23.43` → `0.23.45` in `Cargo.lock`**
  ([RUSTSEC-2026-0285](https://rustsec.org/advisories/RUSTSEC-2026-0285),
  [GHSA-2mjx-qc3c-rqvc](https://github.com/rustls/rustls/security/advisories/GHSA-2mjx-qc3c-rqvc)).
  rustls accepted TLS 1.3 handshake messages sent at the wrong encryption level
  when they followed a key-changing message in the same record, which RFC 8446
  §5.1 requires be terminated with an `unexpected_message` alert. Be exact about
  the reach, because *a high-severity advisory in a published crate's graph* and
  what actually happened here are different claims:
  `cargo tree -e normal -i rustls --all-features` prints **nothing to print**.
  There is no non-dev edge to `rustls` anywhere in this workspace. It enters
  twice, both times through `[dev-dependencies]` — `happenstance-neon`'s live
  HTTPS test transport names it directly, and `happenstance-postgres` reaches it
  through `testcontainers` → `bollard`. Nobody who installs either crate
  resolves it. What the advisory did break is the gate itself, which runs
  `cargo deny check advisories` both as its own CI job and inside
  `cargo xtask ci`; that one cause accounts for all four jobs that were failing.
- **No library code changed**, and every crate is republished at the same number
  so the set stays in lockstep, the testkit included. What a reader gains from
  the new version is that the published `.crate` tarballs carry a `Cargo.lock`
  that `cargo deny` passes — which is what an auditor who unpacks or vendors one
  actually looks at.

## [0.3.1] — 2026-09-11

A description-only release. crates.io shows a crate's manifest `description`
verbatim and changes it only with a new version, and three of the seven still
described the crate as it was before it had a projection role. No code moves;
every crate is republished at the same number so the set stays in lockstep.

### Changed

- **`happenstance-core`, `happenstance-testkit` and `happenstance-neon` describe
  their projection role.** The contract crate names `ProjectionStore` as one of
  its two ports and `MemoryProjectionStore` as one of its two reference stores;
  the testkit names the projection suite it has carried since phase 6; Neon
  names the projection store it ships. `xtask reserve`'s placeholder table moves
  with them, as its own test requires.

## [0.3.0] — 2026-09-11

The projection port joins the promise. `0.2.0` froze `EventStore` and shipped
`ProjectionStore` behind an off-by-default feature with a written exemption,
because the far end of the axis its freeze condition named could not be built
through the port's own signatures. This release moves those signatures, builds
that far end, proves the port against it, and freezes it — so from here the
`[FROZEN]` `PS` clauses in [`spec/SPECIFICATION.md`](spec/SPECIFICATION.md)
are semver-binding exactly as the `ES` ones are.

**Read the first entry below before upgrading an adapter.** It is a breaking
change to `ProjectionStore` and `ProjectionProbe` as they stood at `0.2.0`.
The exemption that feature carried is what made it a minor bump rather than a
major; it is the last change that exemption will ever cover, because the
surface it covered is now frozen.

All seven crates move to `0.3.0` together, `happenstance-testkit` included:
its projection rules drive the moved seam, so a `0.2.0` fixture author takes
this release with the contract crate rather than beside it.

### Changed

- **The projection port's probe seam and `begin` moved, under ADR-0062.**
  `ProjectionStore::begin` is `async` and fallible, and `ProjectionProbe`'s
  three batch-touching members — `probe_write`, `probe_delete_all`,
  `probe_read_through` — take `&mut Self::Batch` and return a future of a
  `Result`. Breaking to every implementer of either trait, and exempt from
  semver because both live behind `unstable-projection`, which is what the
  exemption was kept for. The reason is the finding ADR-0060 recorded: the old
  signatures made a batch that is a live transaction impossible to build for
  `sqlx` and impossible to *report* for any driver, so the suite could not tell
  the two ends of PS-2's batch-shape axis apart. PS-6's own falsifier — *"an
  adapter that must reserve something from the server before the first
  write"* — had fired on `sqlx`'s `BEGIN`, and this is that firing recorded.
  A buffering adapter's `begin` is a future that is ready at its first poll and
  costs no round trip; `happenstance-neon` proves it over a transport that
  fails every request. The typed runner gains `ProjectionError::Begin` and
  loses `ProjectionError::Rollback`: it now pulls a chunk's first event
  *before* opening a batch, so an empty replay — or one whose last chunk was
  exactly `chunk` long — never opens a write set it would only roll back,
  which was free for a buffer and is a `BEGIN` round trip for a live
  transaction. The arm that reported that rollback failing is produced
  nowhere and is gone.
- **`happenstance-postgres` carries a second projection store,
  `LivePostgresProjectionStore`, whose batch is a `sqlx::Transaction`.** It is
  the far end of PS-2's axis: it declares `READS_THROUGH_BATCH = true`
  truthfully and passes all seventeen rules against a live server, with
  `batch_reads_reflect_pending_writes` and `rebuild_is_chunk_size_invariant`
  reported as runs rather than skips for the first time on any adapter over a
  real database. It is an instrument for the port's freeze rather than a
  product: the typed layer's `Projection::apply` is synchronous and cannot
  issue a statement into a live transaction, so an application still uses
  `PostgresProjectionStore`. **PS-2's bar is met as written.**
- **The `unstable-projection` gate is lifted on `happenstance-core`, under
  ADR-0063.** `ProjectionStore`, its value types, `MemoryProjectionStore` and
  `ProjectionProbe` (still behind `conformance`) are unconditional, and the
  `[FROZEN]` `PS` clauses are semver-binding exactly as the `ES` ones are. PS-3
  is retired; PS-4, PS-5 and PS-12 are frozen on the two ends of the axis
  passing; PS-34 is retired with PS-5 frozen; PS-6 stays provisional under
  ADR-0062. The feature is **retained, empty**, on `happenstance-core` —
  removing a feature is a breaking change and a `0.2.0` manifest names it —
  and `conformance` implies nothing again. Adapters' `projection-store` flags
  no longer forward it. `happenstance`'s `unstable-projection` keeps gating the
  typed runner, now for the runner's own reason (`Projection::apply` is
  synchronous), and no longer forwards to the contract crate. A consumer of
  the port drops the feature from their dependency line; a consumer of the
  runner keeps it.

## [0.2.0] — 2026-09-10

The first stable release, and the first to carry all seven crates. What the
number promises is narrower than the word *stable* usually implies, and the
two halves are worth separating: the `EventStore` clauses marked `[FROZEN]`
in [`spec/SPECIFICATION.md`](spec/SPECIFICATION.md) are semver-binding from
here, and `ProjectionStore` is not — it ships behind an off-by-default
`unstable-projection` feature with a written semver exemption. Four adapters
clear its suite; the freeze waits on a replacement for PS-2's axis, whose far
end the port's own signatures make unreachable.

`happenstance-sqlite` and `happenstance-cloudflare` join the published set.
Both previously held a `0.0.0` placeholder, which is not a predecessor: there
is no upgrade path from it because there was never anything under it.

`0.2.0-alpha.1` is yanked, so the resolvable set is one version.

### Added

- **Two conformance rules closing the append condition's multi-tag gap, 93 → 95**
  (ES-27), with the wrong implementation they reject. One new mutant lands with
  them.

  **`condition_matches_on_every_tag_in_an_item`** rejects
  `FirstTagOnlyConditionStore`: a store that keys its compare-and-swap on
  `tags[0]` and ignores the rest, so a boundary the caller drew as *(course c1
  AND student s1)* is enforced as *(course c1)* — strictly wider, so commands
  that share no consistency boundary begin to conflict. That is the construction
  a conditional-write KV store is pushed toward rather than a strawman: a
  condition has to become a **key** there, and a key is one value.
  **`condition_matching_every_tag_rejects_the_append`** is its liveness mirror,
  so the admission the first rule requires is a verdict rather than an inability
  to reject anything.

  Nothing could see the defect before, because **no append condition anywhere in
  the suite had ever carried two tags**. The read path had been held to the same
  proposition since the beginning (`query_item_rejects_partial_tag_overlap`); the
  condition path had not, and the two are answered by different machinery in any
  store that does not hand both to one query engine. Every adapter in this
  workspace passes for free, which is the finding rather than the reassurance.

  **Adapter authors: this is a minor bump to `happenstance-testkit` that can turn
  a passing adapter red**, which is the case the front page tells you to pin
  exactly for. It lands before the first real publication precisely so that
  nobody is pinned to a suite without it.

- **`Fixture::READ_YOUR_OWN_WRITES`**, a defaulted capability constant. Declining
  it makes the generated model family report a stated skip instead of running.

  Defaulted to `SUPPORTED` — the opposite polarity to every other capability on
  the trait, and deliberately: read-your-own-writes is what almost every store
  offers for free, so a fixture that says nothing must keep being held to it.
  Only a store whose reads carry a visibility frontier need decline, and both
  `happenstance-postgres` and `happenstance-neon` now do, each in its own words.

  It exists because the model family predicts whether a conditional append will
  be **rejected** from what a read **showed** it, and on a frontier store those
  are deliberately different sets — the condition asks what the store *holds*.
  Waiting for the frontier is not available either: `[FROZEN]` CF-33 forbids a
  conformance rule from reading a clock, and names this exact pathology in its
  own `Rejects:` — a rule that passes on the author's machine and fails on a
  loaded CI runner.

- **`happenstance-postgres` and `happenstance-neon` join the published set**, at
  the `0.2.0` release review. Both previously held `0.0.0` placeholders, which are
  not predecessors: there is no upgrade path from one because there was never
  anything under it.

  The release set was **five, decided**, and the owner re-opened it. What changed
  between the two decisions is that both crates stopped being skeletons:
  `happenstance-postgres` clears 107 of 107 gated tests in its event-store binary
  against a live PostgreSQL 17.10, including the concurrency family at 64
  contenders — the first adapter here to clear that family against a store which
  does not serialise its writers, and `happenstance-neon` is the second — and
  clears the projection suite beside it. `happenstance-neon` clears its own
  suites against a live Neon endpoint.

  `happenstance-neon` ships with **one conformance rule it does not pass**:
  `read_result_is_stable_under_concurrent_append` is a network race for a store
  whose read and append are two independent HTTP requests, and ES-11's own
  `[PROVISIONAL]` marker named a one-shot-HTTP adapter as the thing that would
  falsify it. The clause is owed an amendment; the crate's README names the rule,
  the measurement and the reason rather than leaving it to be found in CI.

  `happenstance-ladybug` is finished and is **not** published: `lbug` does not
  render on docs.rs, which is this project's bar for a published crate.

- **`happenstance-postgres` has a projection store.** `PostgresProjectionStore`
  implements `SendProjectionStore` over a live server and clears the projection
  conformance suite: 17 rules, 14 run and 3 reported as skips, against
  PostgreSQL 17.10. It is the first projection adapter over storage this
  workspace does not control, which is the count PS-18's and PS-38's deferrals
  were both waiting on.

  Its batch is **not** `sqlx::Transaction<'static, Postgres>`, which the skeleton
  declared. That binding cannot be discharged: `begin` is total, synchronous and
  infallible, every route to a `sqlx` transaction is `async` and fallible, and
  `ProjectionProbe::probe_write` is synchronous and infallible too — so there is
  no point at which the adapter could issue a statement into a live transaction
  even if it had one. Five `todo!()` bodies type-checked against it regardless,
  because `!` coerces to everything. The batch is an owned, `Send`, `'static`
  list of parameterised statements replayed inside a transaction that `commit`
  and `reset` open for themselves; PS-5's owned-batch evidence is untouched,
  because the type is still owned and still `'static`.

  **This settles something about PS-2 that is not the adapter's to change.** The
  clause is `[FROZEN]` and names a live-transaction adapter as the far end of the
  batch-shape axis still to be built, offering `rusqlite` or `sqlx`. Both are now
  refuted, each by its own mechanism: `rusqlite`'s `Transaction<'_>` is `!Send`
  and costs the `SendProjectionStore` impl, and `sqlx`'s cannot be produced by a
  total synchronous `begin`. For the two drivers the clause names, the port's own
  signatures forbid the axis end rather than merely leaving it unbuilt.

  `READS_THROUGH_BATCH` is `false` and the cost is stated rather than left to be
  discovered: a projection whose `apply` must read what it has already written in
  the same batch cannot be written against this adapter.

- **`PostgresFixture` arms `READ_FAULT`.** It is the one paged adapter in the
  workspace — `PgReadStream` `FETCH`es a server-side cursor per chunk — and it
  had been declining the capability in the testkit's own words, which CF-18's
  declension-by-inheritance check surfaced.
  `arming_a_read_fault_makes_the_stream_yield_an_error` now runs against it and
  passes: the stream yields an `Err` **item** rather than ending, so this adapter
  does not report a fetch failure as the end of the log.

  Neither injection the fixture's own declension named survives contact, and both
  are recorded rather than quietly replaced. Arming happens *before* the read
  starts, so there is no reader backend to terminate and no cursor to close;
  terminating an idle pooled backend is absorbed by the pool, which is CF-39's
  named hazard arriving one step earlier; and a cursor is session-local. What is
  injected instead is a view whose `WHERE` raises above a threshold, so the fault
  arrives while the `FETCH` is producing rows.

- **A conformance rule for the one pair of read options the suite never put on
  the same read — breaking in practice, so pin `happenstance-testkit` exactly
  before taking it.** `happenstance-testkit` gains
  **`read_to_composes_with_limit`**, the ninety-third event-store rule: a closed
  window and a row budget together, with the **budget the smaller** of the two.

  The defect it detects is a budget that never reaches the windowed statement,
  because a closed window is a different statement from a page:

  ```text
  if let Some(to) = options.to {
      self.read_window(options.from, to)   // <- limit never reaches here
  } else {
      self.read_paged(options.from, options.limit)
  }
  ```

  The reasoning behind it is an argument rather than a slip: *the caller gave me
  both ends of the window, so the window is the bound that matters and the row
  budget is redundant.* It is redundant exactly while the budget is the larger of
  the two — which is the case an author checks by hand — and it is the whole
  point when the budget is smaller, which is the case a backfill worker is in on
  every call but its last. VT-29 already states the converse of the same
  confusion: `limit` cannot stand in for `to`. Neither stands in for the other.

  `WindowedPagingBudgetStore` is that adapter, and it **passed all ninety-two
  rules that preceded this one** — measured, by registering it with an empty
  failure list and letting the meta-test drive every rule at it, not argued. The
  bound's own three rules issue no budget; the budget's own rules issue no bound;
  and with the budget smaller than the window even `ToBoundIgnoredStore` and
  `ToIsExclusiveStore` answer this read correctly, because the budget masks the
  bound. What a caller loses is the page it sized: it asked for five hundred
  events of its window and got the window, with `Ok` everywhere.

  **One argument this retires.** `read_from_composes_with_limit` landed with a
  note saying no such rule was owed, because `to` and `limit` both cut the back
  of a read and therefore commute. The commutation is real, and it has been
  measured: the wrong implementation an adversarial review proposed for the pair
  — the budget applied before the bound — answers every read exactly as the
  reference implementation does, in both directions, and is deliberately **not**
  registered. But commuting is a statement about the *order* two options are
  applied in, and this defect is about *applicability*: it drops one option
  because the other is present. The note is corrected in place rather than
  deleted.
- **A conformance rule that turns a model-only defect into an ordinary one —
  breaking in practice, so pin `happenstance-testkit` exactly before taking it.**
  `happenstance-testkit` gains **`read_to_composes_with_multi_item_query`**, the
  ninety-second event-store rule: `ReadOptions::to` against a **filtering**
  query.

  The defect it detects is the textbook operator-precedence bug on the upper
  bound:

  ```text
  WHERE type = ? OR tag = ? AND position <= ?
  ```

  `AND` binds tighter than `OR`, so the window's top is conjoined with the last
  disjunct alone and every event matching an earlier item comes back from above
  the window. It is what an adapter produces when the `to` clause is appended to
  a `WHERE` string that already carries a disjunction someone else built — which
  is how a `WHERE` clause gets built anywhere the driver cannot take a query
  tree. The caller it breaks is a bounded backfill worker owning `[1, H]` while a
  tail worker owns everything above it: the backfill reads past its own window
  and re-delivers events the tail worker has already processed, with `Ok`
  everywhere and no error to log.

  **What is new here is not the store but where it can be seen.**
  `UnparenthesisedToPredicateStore` was already in the registry, filed as caught
  by the *model* family alone — an honest record of a real hole, and a worse one
  than it looked: that family is behind the optional `proptest` dependency **and**
  behind `cfg(not(target_arch = "wasm32"))`. The two adapters in this workspace
  that will build their predicate by concatenation and run on that target,
  `happenstance-cloudflare` and `happenstance-neon`, ran nothing at all that
  could see it. All three existing `to` rules issue `Query::all()`, where there
  is nothing for the `OR` to bind wrongly across, and the lower bound is
  conjoined correctly, so `read_from_composes_with_multi_item_query` passes it
  too. It is an ordinary mutant now, failing exactly one rule.

  CF-12 closed this gap for `from` at phase 3; ES-16 is the clause that closes it
  for `to`, and its rule list names the new rule.
- **`happenstance-cloudflare` publishes the two query widths it plans against:
  `CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT` (400),
  `MAX_QUERY_PARAMETERS_PER_STATEMENT` (30,000) and
  `planned_statement_count`.** They are the sibling's numbers, and deliberately
  so: both are properties of the SQLite underneath a Durable Object's storage
  rather than of either adapter, so two adapters over one engine disagreeing
  about them would be two guesses rather than one measurement.

  They are **not** a fourth row of the crate's *capacity limits* table and must
  not be read as one. Every row there is a value the store **refuses**, naming
  the `StoreLimit` it refuses with; a query wider than either of these is
  chunked and merged, never refused. The front page carries them under *The
  query widths this store does not refuse*, with
  `planned_statement_count` as the way to ask the question directly.

  Published because VT-23 does *not* ask for them. Unlike VT-21, VT-22 and
  VT-24 it imposes no documentation obligation, and that silence is how two
  adapters shipped under one contract at one version came to have materially
  different query capability with nothing on either page to compare. Additive,
  and free only until `0.2.0`.
- **`happenstance-sqlite` publishes its second query ceiling:
  `SqliteEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT`.** SQLite pushes back in
  two units and the crate declared one of them. `MAX_QUERY_ARMS_PER_STATEMENT`
  bounds the arms of a `UNION` against `SQLITE_MAX_COMPOUND_SELECT`; this bounds
  the bound parameters of one statement against `SQLITE_MAX_VARIABLE_NUMBER`,
  which the translation spends one per tag and one per type of every item in a
  chunk. The two axes move independently: 400 items of a single tag each is 400
  arms and 400 parameters, and the same 400 items at `MAX_TAGS_PER_EVENT` tags
  apiece is still 400 arms and **51,200** parameters against a limit of 32,766.

  It is public for the reason the arm width is public — a test that has to guess
  the boundary is a test that stops crossing it — and its value is `30_000`, the
  same `PARAMETER_BUDGET` the multi-row tag insert has chunked to since the write
  path was written. Additive, and free only until `0.2.0` turns it into a
  promise.
- **`happenstance` no longer glob re-exports `happenstance-core`, and the
  contract's projection surface no longer arrives without the feature that
  gates it.** The crate root's `pub use happenstance_core::*;` became an
  explicit, `#[cfg]`-carrying list of every contract item, name by name.

  The glob re-exported whatever the **compiled** contract crate exposed, and the
  contract gates its projection items on **its own** `unstable-projection`, not
  on this crate's. `happenstance-testkit` is this crate's dev-dependency and
  enables that feature unconditionally, so under `cargo test` —
  and in any consumer graph where a second crate asks for it —
  `happenstance::Checkpoint`, `::ProjectionId`, `::ProjectionStore`,
  `::SendProjectionStore`, `::Authority`, `::CommitError`, `::ResetError`,
  `::ProjectionProbe`, `::projection` and `::MemoryProjectionStore` all resolved
  with `unstable-projection` **off**. The manifest promises the opposite: *"A
  reader has to type the word `unstable` before any of them is in their build."*
  The user-visible shape is an auto-import — `happenstance::Checkpoint` offered
  by an editor, accepted into library code, compiling under `cargo test` and
  failing under `cargo build`.

  **Breaking, narrowly**, and free only at `0.2.0-alpha.1`: anyone who reached a
  leaked path loses it and gains the feature flag that was always meant to be
  the door. `ProjectionProbe` is gone from this crate outright — the contract
  gates it on `conformance`, a feature `happenstance` does not forward, so no
  consumer of this crate could turn it on *or* off. It is a test double and it
  lives in `happenstance-testkit`.

  The glob's second cost was quieter and is closed by the same change: every
  future addition to `happenstance-core` was an addition to `happenstance`'s
  public surface with nobody reviewing it, and a name added to both crates was a
  hard break in a crate that had not changed. An explicit list makes that
  collision `error[E0255]` in the commit that causes it.

  `crates/happenstance/tests/contract_surface.rs` is what holds it: it derives
  each item's gate from `happenstance-core`'s own crate root and compares it
  against the hand-written list here, so a contract item added behind a feature
  and mirrored here without one fails at home rather than on docs.rs.

- **A second conformance rule, breaking in practice for the same reason: pin
  `happenstance-testkit` exactly before taking this.** `happenstance-testkit`
  gains **`arming_a_read_fault_makes_the_stream_yield_an_error`**, and with it
  `Fixture::READ_FAULT` and `Fixture::arm_read_fault` — both **defaulted**, so no
  existing fixture has to change and a fixture that says nothing declines and
  reports a skip.

  It closes a hole with a shape worth stating: `EventStore::read` yields
  `Result<SequencedEvent, Self::Error>` **per item**, and until now nothing in
  the suite ever reached that `Err` arm. `Fixture` carried `MID_BATCH_FAULT` for
  the write path and no read-path analogue, so no rule could induce a read
  fault, no mutant modelled one, and the wrong implementation is one line:

  ```text
  let Ok(page) = fetch().await else { return Poll::Ready(None) };
  ```

  A failed fetch reported as the end of the log. Every consumer downstream reads
  `Ok`: a projection runner replays a short prefix, checkpoints at the truncation
  point, and never applies the rest — with no error anywhere to log. The store
  measured **0 of 89** rules failed with no way to arm it, and **22** with the
  fault armed by hand; the suite was not blind to the consequence, it had no way
  to produce one. It is now `SwallowedReadFaultStore` in the testkit's own
  mutation registry, and `PagedStreamStore` beside it is the same paging store
  meeting the same fault and yielding the `Err` the port provides for.

  A fixture whose store can absorb every read fault it is able to arm MUST
  decline the capability with that as its stated reason, which is CF-39's shape
  one path over.
- **One conformance rule, and it is breaking in practice: pin
  `happenstance-testkit` exactly before taking this.** `happenstance-testkit`
  gains **`read_from_composes_with_limit`**, the ninetieth event-store rule. An
  adapter that passes today can go red on it, which is what the note at the top
  of this file means when it says to treat a minor bump of this crate as a break;
  CF-29 makes that policy rather than advice. `0.2.0` is the cheap moment to take
  it, because it is the release that creates the adapter population — the same
  rule landing at `0.2.1` costs every adapter a red build.

  The defect it detects is a forward read that branches on the presence of a
  cursor and never threads the caller's budget into that branch:

  ```text
  if let Some(from) = options.from {
      self.read_resume(from)          // <- limit never reaches here
  } else {
      self.read_paged(options.limit)
  }
  ```

  That is the order a SQL adapter is written in — the paging query first, the
  resume cursor threaded through it afterwards — and it survived every rule the
  suite had. Three `[FROZEN]` clauses name forwards `from` composed with `limit`
  as the consumer that motivates them: ES-14's budget over the whole ordered
  result, VT-28's paging loop writing `.limit(budget - fetched)`, and CF-12's
  cursor over a multi-item query. The suite composed `from` with `to`, with
  `backwards`, and with `backwards` **and** `limit` — and issued forwards `from`
  with `limit` at no call site at all. A store with exactly that defect and its
  backwards branch left correct passed all eighty-nine rules and was
  indistinguishable from a conformant one.

  What a caller loses without the rule is a page it sized. A projection runner
  that asks for five hundred events from its checkpoint is handed the whole
  stream instead, the read model behind it buffers a batch nobody budgeted for,
  and the loop's own arithmetic is arithmetic about a number the store ignored.
  Nothing errors, so nothing retries, and the ceiling that the budget existed to
  hold stops holding. The rule reads through a **two-item** query at a window
  that straddles both items' matches, so it also rejects the two adapter shapes
  that get the merged result wrong under a budget — the unparenthesised
  `WHERE a OR b AND position >= ?`, whose cursor binds to the last item alone,
  and the store that emits one statement per query item and writes `LIMIT n` onto
  each of them.
- **Every published crate now re-exports the crates its own public signatures
  name.** `happenstance-core` re-exports `futures_core` (it already re-exported
  `bytes`); `happenstance-sqlite` re-exports `rusqlite` and `happenstance_core`;
  `happenstance-cloudflare` re-exports `worker` and `happenstance_core`; and
  `happenstance` re-exports `happenstance_core`. Before this, `pub use
  happenstance_core;` appeared in **no** crate, so a consumer implementing
  against `SqliteEventStore` had no way to name `Query` or `AppendCondition`
  except by adding a `happenstance-core` line the resolver was free to fork on.

  What a re-export buys is *type identity and discoverability* — the
  `rusqlite::Error` you match on is the one the adapter's error enum actually
  carries, rather than a second copy that prints the same and meets you as
  `error[E0308]` on the error path. It is not a substitute for your own
  dependency line and it forwards no features you did not enable. Each path is
  proved to resolve from outside its crate by a doctest.

- **Four demonstration applications, each on a real SQLite file.** Between them
  the existing three examples left the library's most compelling behaviour
  undemonstrated: nothing rebuilt a read model, nothing drew a consistency
  boundary that was not an entity, nothing ran in two processes, and nothing
  exercised ADR-0021's codec tag. `examples/rebuilding-read-models` operates
  four views — two skewed against each other, a blue/green backfill and its
  promotion, a reset and a rebuild at two chunk sizes, and one poisoned by a
  field the log does not carry, which stalls only itself.
  `examples/handles-and-quotas` composes three scopes with no aggregate behind
  any of them — a unique name over an unbounded set, a per-owner quota, and an
  idempotent delivery — into one append condition, and is the first place this
  project has written down command-retry idempotency.
  `examples/telemetry-across-codecs` puts JSON and postcard payloads and two
  event shapes in one log and reads them with one fold naming one codec.
  `examples/tickets-over-http` runs an HTTP API and a projection runner as
  separate processes over one file, races fourteen clients across fourteen
  sockets without overselling a five-seat show, and answers `202` until the
  view has reached the position the caller wrote at. All four are registered in
  `xtask/src/proof.rs`, so the gate runs them rather than compiling them.

- **WF-11's falsifier has been fired at, and the answer is on file.** The clause
  has carried a `[PROVISIONAL]` marker since phase 5 on a falsifier needing two
  things in one place — a memory ceiling that is real, and a payload large enough
  to hit it — and until the conformance suite executed on `wasm32` this workspace
  had neither. `crates/happenstance-cloudflare/tests/wf11_memory_ceiling.rs` is
  the first memory measurement this repository has ever taken: it walks
  `core::arch::wasm32::memory_grow` up the isolate under the gate's own `wasm32`
  step, then drives payloads sized against what it finds through
  `happenstance-core`'s real human-readable payload encode, with the binary
  encode of the *same* bytes beside it as the control that stops the number being
  vacuous.

  What it found, on the runner the gate actually has: no ceiling. The host
  granted every one of the 2,047 pages the probe asked for — taking linear memory
  to 142,147,584 bytes, past the platform's own documented 128 MiB per-isolate
  limit — and refused nothing. So the verdict is *(c) the condition is not
  constructible here*, which is an answer rather than a shrug: it names the
  missing element (an isolate that enforces the documented ceiling) and what
  would supply it, and it records that at that ceiling the arithmetic puts the
  firing payload at 36,604,834 bytes — thirty-five times the 1 MiB this store
  will accept.

  The encoder was exercised, and that is asserted rather than assumed. At the
  340 KiB reference payload the human-readable path costs 464,218 bytes against
  the binary path's 348,163 — the two figures ADR-0016's own measurement table
  publishes, reproduced here on `wasm32` from the same published seed — and it
  grew linear memory by 31 pages against 17 on identical bytes. A run in which
  those two agreed would mean the encoder was never reached, and the probe fails
  rather than reporting one.

  No wire format changed, no clause moved, and no public API gained anything:
  the three dependencies this needed live only in
  `[target.'cfg(target_arch = "wasm32")'.dev-dependencies]`, so
  `cargo tree -p happenstance-cloudflare -e normal` is unchanged and `base64` —
  the crate `happenstance-core`'s `serde` feature adds — is absent from that
  graph entirely.

- **The Cloudflare Durable Object adapter declares its capacity limits and arms a
  mid-batch fault, so three rules that skipped everywhere now run somewhere.**
  `CloudflareFixture` states `MAX_EVENT_DATA_LEN = 1 MiB`,
  `MAX_TAGS_PER_EVENT = 1024` and `MAX_EVENTS_PER_BATCH = 1024`, and
  `CloudflareEventStore` refuses above each of them before issuing any SQL — which
  is what lets the refusal name *which* ceiling was crossed.

  `append_reports_exceeded_store_limits` detects a store that accepts a payload
  one byte over its stated ceiling, that refuses it through `AppendError::Store`
  where a caller cannot tell a capacity refusal from a transient failure, that
  truncates instead of refusing, or that clamps a batch to what one statement can
  carry and answers `Ok` for the part it wrote. Until now it had never run against
  a real adapter: every fixture in the tree left all three constants at `None`, so
  it reported a skip everywhere and certified nothing.

  `MID_BATCH_FAULT` is claimed for the first time in the workspace, with the
  mechanism stated as CF-39 requires: a real SQLite trigger on the `event` table
  — `BEFORE INSERT … RAISE(ABORT, …)` behind a countdown — armed by the fixture,
  so it is SQLite that refuses the *k*-th row, inside the statement the adapter
  itself issued. The store cannot absorb it: a Durable Object rejects transaction
  control through `sql.exec()`, so there is no `SAVEPOINT` to roll back to and
  the adapter undoes the batch itself.
  `arming_a_mid_batch_fault_makes_the_append_fail` detects a fixture that claims
  the capability with an empty arm, and `append_is_atomic_under_a_mid_batch_fault`
  detects a store that leaves the rows it managed to write behind. The negative
  control was run: with the arm removed, the first goes red naming the
  `NoopFaultFixture` shape.

  A trigger rather than a hook on the JavaScript host this crate ships for its
  own tests, and the difference is the claim's whole content: a host-armed fault
  is a property of the **double**, and swapping the runtime underneath the
  adapter would take the capability with it while two rules went on printing
  green. The standing control is
  `fixture_contract::the_armed_fault_is_a_real_trigger_inside_the_store`, which
  reads the trigger's own `RAISE` text back out of the caller-visible error —
  a string that exists nowhere but in SQL.

  **The three numbers are this adapter's declared refusal policy, not
  measurements of a physical wall.** No per-value wall was observable on the
  executing host at 8 MiB of payload, 16,384 tags or 8,192 consecutive inserts,
  and that host is a Node process rather than `workerd`, so it enforces none of
  the Durable Object platform's documented caps. Each number is instead seeded
  from Cloudflare's documented 2 MiB row cap and reduced by this adapter's
  measured per-row overhead; the failure to locate the wall is recorded as the
  central finding of `experiments/durable-object-limits/`, which is reproducible
  and deliberately not in the gate. What the gate checks on every run is the
  promise CF-40 actually makes — the declared value accepted, one more refused,
  naming the ceiling it crossed — in both directions. The constant that enforces
  them is called `Ceilings::DECLARED` and the adapter-local guard is called
  `the_three_store_limits_are_declared_not_defaulted`, so a reader who greps a
  name and never opens the experiment is told the same thing this paragraph
  says.

- **The Cloudflare Durable Object adapter now runs the event-store conformance
  suite, on `wasm32-unknown-unknown`, inside `cargo xtask ci`.** Every rule
  `for_each_event_store_rule!` declares is executed against a
  `CloudflareFixture` under `wasm-bindgen-test-runner` — not compiled, not
  asserted in prose, executed, in the same command and the same terminal scroll
  as the rest of the gate. It is CF-23's third harness (`wasm-bindgen-test`)
  applied for the first time to an adapter rather than to the testkit's own
  fixture, and it is the first time any rule has run against the workspace's only
  `!Send` store on the target the two-flavour port design (ADR-0001) was paid
  for.

  **What it runs against, precisely: not `workerd`.** The storage under the
  adapter is a `DurableObjectState`-shaped shim shipped in this crate, backed by
  Node's own `node:sqlite` — real SQLite reached through `worker`'s real
  `wasm-bindgen` externs by the same `state.storage().sql()` a
  `#[durable_object]` class calls, so what is doubled is the runtime and never
  the adapter. There is no isolate, no eviction, no hibernation and none of the
  platform's own storage ceilings. Getting a `workerd`-class runner
  (`wrangler` / `miniflare` / `vitest-pool-workers`) inside `cargo xtask ci` is
  an escalated **blocking finding** rather than a degradation this project
  absorbed, and it is ADR-0023's to settle; until it is, the two provisional
  answers are the capacity limits above and what a real isolate restart would do
  to an acknowledged write.

  The harness is three lines of the shipped `event_store_conformance!` macro. It
  defines no emitter, names no rule and carries no `#[cfg]` over any individual
  rule, because the one wrong implementation nothing in this tree could grep for
  is a bespoke emitter that quietly drops the rules a runtime cannot pass:
  `no_orphan_rules` reads `suite.rs`'s source and never looks at a harness, and
  `capability_skips_are_reported` runs inside the testkit's own binary. The
  detector is therefore outside the process — `xtask`'s executed-target registry
  asserts every enumerated rule out of the target's own `cargo test -- --list`
  before the run starts, so an emptied, `cfg`-ed-away, renamed or under-emitting
  target fails with a message naming what is missing rather than exiting 0 on
  `running 0 tests`.

  The adapter joined by **adding a row** to that registry: no second gate step,
  no second runner wiring, no second `--target` plumbing.

  `CloudflareFixture` declines nothing, so this run prints **no** `SKIP` line of
  its own — which would have left CF-18's reporting path with no live instance
  anywhere in the gate. `fixture_contract` supplies one: a declining fixture
  defined beside the real one, handed to two of the shipped capability-gated
  rules, whose `SKIP <rule>: fixture declines <CAPABILITY> — <reason>` lines are
  emitted through the same `console_log!` sink `__emit_wasm` uses and asserted
  on. The same fixture is what makes the reason-quality guard non-vacuous: it
  had been walking three `SUPPORTED` capabilities and asserting nothing.

  What this run does not claim is stated where a reader lands, in the crate's
  own documentation: the
  concurrency family is not invoked, because it binds `Store: Send` and needs
  threads to spawn, and a `!Send` adapter on a single-threaded target cannot
  invoke it and is not expected to; the model family is not in the dependency
  graph on this target at all.

- **`cargo xtask ci` now *executes* the conformance rules on
  `wasm32-unknown-unknown`, rather than compiling harnesses that run
  elsewhere.** Two rows join the gate. `wasm32 run of the conformance rules`
  drives every `wasm32`-capable conformance target in `happenstance-testkit`
  through `wasm-bindgen-test-runner`: the event-store rules against
  `MemoryFixture` (`memory_conformance_wasm`), the same rules against
  `LocalMemoryEventStore` — the workspace's only genuinely `!Send` store
  (`local_conformance`) — and the projection rules against
  `MemoryProjectionFixture` (`projection_conformance_wasm`), each held to its own
  enumeration. In the same command a contributor types, and on all three runners
  the CI `gate` job matrices over rather than on `ubuntu-latest` alone. Before
  this, every wasm32 step in the gate was a `cargo check`, and `#[tokio::test]`
  type-checks for that target and then cannot run on it: precisely the gap CF-23
  is about. The standalone `wasm-conformance` GitHub Actions job that used to
  carry this claim is retired in favour of the in-gate step, and its
  `Cargo.lock`-resolved `wasm-bindgen-cli` version and install moved into the
  `gate` job.

  The second row, `wasm32 conformance targets are non-vacuous`, is what makes
  the first safe to probe. `cargo test` exits 0 on `running 0 tests`, so naming
  a target is checking a filename — the argument `xtask/src/proof.rs` was
  written for, now applied to targets nobody was running. Before anything
  executes, every rule the target's own enumeration declares must appear in its
  `--list`, which is what a wasm32-only subset would fail; and a second,
  **mandatory** step reads each target's source with no runner at all, so an
  emptied file, one rewired away from its `wasm32` emitter, one carrying a
  hand-written rule list, or a deleted registration fails on every machine —
  including the machines where the run itself prints `skipped:`. That row also
  scans the harness directory and fails a `wasm32` harness with no registration,
  which is what holds the list to the retired job's coverage rather than to
  whoever last edited it. The executed targets are a declared list, so the
  Cloudflare conformance target arrives as a row rather than as a second step.

  The run passes `--nocapture`, and that is not verbosity: `println!` is a
  silent discard on `wasm32-unknown-unknown`, so a fixture's
  `SKIP <rule>: <reason>` line reaches the terminal only when the runner is told
  not to capture. It is this target's idiom for the `--show-output` the host
  `tests` step carries, and not a synonym — `wasm-bindgen-test-runner` rejects
  `--show-output` outright. The gate also refuses a runner whose version does
  not match the `wasm-bindgen` in `Cargo.lock`, naming both versions and the
  `cargo install` line that reconciles them, because the alternative is a schema
  mismatch surfacing part way through a test binary as though the suite had
  broken.

- **`recorded_time_survives_a_reopen` finally has a negative control that reaches
  its own sentence.** The rule asserts three things in order — the event survived
  the reopen, it is at the same position, and *`recorded_at` is unchanged* — and
  only the third is its reason for existing. Until now the one registered store
  that failed it, `LosingFixture`, failed at the **first** assertion: its events
  are gone, so the stamp comparison never executed and the rule's headline
  sentence had never been shown to bite. `RestampingFixture` is the control that
  does. The defect it encodes is a real first schema: a migration that stores
  payload, type and tags and **no `recorded_at` column**, so opening the store
  reconstructs the log by replaying rows and stamping them at open time. Every
  event still returns, at its own position, under its own identity — the single
  thing lost is the one clock reading whose provenance the log itself attested,
  and an adapter that ships it hands every auditor the time of the last restart
  with no error and no symptom. It fails exactly that one rule and passes
  `acknowledged_writes_survive_a_reopen` and
  `reopened_store_does_not_reissue_an_event_id` beside it, which is what makes it
  a scalpel rather than a second `LosingFixture`; its registry row pins the
  headline message, so a failure at the survival anchor is reported as the wrong
  failure instead of counted as a pass. The re-stamped value is derived from a
  per-fixture reopen generation rather than from a clock: the binary's correct
  stamp is a **constant**, so a naive re-stamp lands on the value it replaced and
  is invisible — that run happened, and the harness reported the store as
  *declared to fail and passed* — while a wall clock would both violate the
  no-clock rule and make the comparison a race at millisecond resolution.
- **`happenstance-testkit` ships a benchmark harness, behind an off-by-default
  `bench` feature — and it is deliberately not part of the bar.**
  `event_store_benchmarks!(MyFixture::new())` is inherited exactly as
  conformance is, one line against the fixture you already wrote, and it adds
  **no** conformance rule: the rule-name list this crate publishes is
  byte-for-byte what it was, `suite.rs` gained no rule, and the family carries
  its own enumeration (`for_each_event_store_benchmark!`) beside the scenarios
  it names. The specification requires performance to be measured by a separate
  harness which is not part of the conformance bar, and this is that harness —
  so **no result it produces can fail a merge**: there is no threshold in it, at
  any budget, and no watchdog. Three scenarios, fixed by their two consumers
  rather than chosen: append throughput over a batch of *n*; conditional append
  under *k* contenders, reporting the committed and rejected counts *separately*
  and distinguishing a condition violation from a store failure, because a run
  in which nobody collided is a measurement of the wrong thing however fast it
  was; and replay of *N* events, once unfiltered and once behind a tag filter.
  *n*, *k* and *N* are the caller's, supplied at the call site. **The clock is
  the caller's too.** Nothing in this crate's `src/` may read one, so the
  harness reports counts and the per-scenario wrapper is the `emit` parameter —
  which puts `criterion`, `divan` or a CSV writer in *your* `dev-dependencies`
  and leaves this crate's exactly two. Four public items behind the feature, in
  the new `bench` module: `BenchmarkParams`, `BenchmarkRecord`, `BenchmarkPass`
  and `scenarios`, plus the macro and two emitters. The feature is additive and
  off by default, so nothing an existing consumer sees moves; it is also
  target-gated, because a Cargo feature is not target-scoped and
  `--all-features` would otherwise reach `wasm32-unknown-unknown`.
  `tests/memory_benchmarks.rs` runs the whole family against `MemoryFixture` on
  every `cargo test --features bench`, so it ships having been executed rather
  than merely compiled.
- **The Durable Object adapter reads.** `happenstance-cloudflare` — still
  `publish = false`, and noted here because it is the workspace's `!Send`
  instrument rather than because it ships — implements `EventStore::read` as
  ADR-0011's **ceiling-and-page**: a position ceiling captured no later than the
  first poll, every statement after the first bounded by it, and no
  `SqlStorageCursor` held across a suspension point. That one mechanism is what
  makes a read on a runtime whose cursor is documented as *not* a stable
  snapshot still be **one sample** (ES-11) that **all items of one query share**
  (ES-12); both clauses name this adapter as the falsifier they were most at
  risk from, and it does not bite. No conformance rule was added or changed, so
  nothing an adapter author is held to moved. With it the crate's last
  `todo!()` is gone and the scoped `#![allow(clippy::todo)]` left with it.
- **The Durable Object adapter's `append` is all-or-none, and now by doing
  rather than by believing.** It had documented the guarantee as the runtime's:
  nothing is awaited mid-batch, so the turn's implicit transaction was taken to
  cover it. That conflated isolation with atomicity. A Durable Object commits
  the turn's writes when the handler returns *normally*, and this adapter
  converts a thrown statement into `Err(…)` and returns normally — so the rows
  written before the throw would have committed. `append` now compensates
  explicitly, discarding the position range a failed batch was assigned, which
  is exact rather than best-effort precisely because nothing is awaited in
  between. A discarded batch leaves a **gap**, never a reused position, because
  an `EventId` is `(store, position)`. When the discard itself fails — an object
  out of room fails the `DELETE` as readily as the `INSERT` — the caller is told
  through the new `CloudflareEventStoreError::PartialBatch`, which carries both
  failures and is the one outcome of `append` after which a retry is unsafe.
- **The gate executes the Cloudflare adapter's `wasm32` tests instead of only
  compiling them.** `xtask` gained `WASM_UNIT_TARGETS`, a registry beside
  `WASM_TARGETS` for `wasm32` test targets that run no conformance rules, and a
  completeness scan over every crate's `src` tree so a
  `#[cfg(all(test, target_arch = "wasm32"))]` module cannot execute nowhere
  unnoticed — the miss the previous milestone's harness scan could not see,
  because it read one directory. `cargo xtask ci` now runs the adapter's
  eighty-one cases on `wasm32-unknown-unknown` wherever the runner resolves.
- **CF-17 says what declaring `REOPEN` commits a fixture to, and the registry
  carries the fixture that lies about it.** A fixture declaring
  `Fixture::REOPEN` supported MUST make `reopen` discard process state over a
  medium that outlives the process's hold on it, MUST state the mechanism, and —
  where its store has no such medium — MUST decline the capability with that as
  its stated reason. **No rule enforces it, and that is the finding rather than
  an omission.** `MID_BATCH_FAULT` is closable because arming it forces the
  append to answer `Err`, which is what CF-39 is written on; reopening has no
  port-observable consequence at all, so a rule rejecting an empty `reopen` over
  a `Vec` would reject an honest one over a real file with it.

  The claim is stronger than "no rule happens to catch it", and the testkit now
  carries the evidence rather than the argument: `LiveHandleReopenFixture` is
  `happenstance-sqlite`'s fixture in miniature — an honest reopen that closes the
  connections the *fixture* holds and leaves the medium alone, because reopening
  a file does not replace it — and it is indistinguishable from an empty `reopen`
  on every observation anyone has proposed. An honest reopen that *replaces* the
  live log is distinguishable, so two honest fixtures sit on opposite sides of
  that partition with the liar on one of them.

  What is new is that the hazard is *stated* and its wrong implementation is
  driven. `NoopReopenFixture` — `REOPEN: SUPPORTED`, `async fn reopen(&self) {}`,
  over a completely correct volatile store — is pinned by
  `reopen_over_claiming_is_undetectable_and_this_is_the_record`, which drives it
  through every rule and asserts the two things that are measurable: it fails
  none of them, and it converts `acknowledged_writes_survive_a_reopen`,
  `reopened_store_does_not_reissue_an_event_id` and
  `recorded_time_survives_a_reopen` — this suite's whole durability certification
  — from reported skips into passes, while an honest twin one line apart reports
  them as skips. The incentive inversion is now measured in-tree and goes red if
  it ever stops being true. No conformance rule was added, so no adapter's build
  changes.
- **`happenstance_testkit::bench::BenchmarkRecord::is_complete`, and the
  completion half of `report` that was documented and never performed.**
  `report`'s own line says it *"asserts that the scenario completed and that the
  record is well-formed"*; only the second half existed, and neither conjunct of
  `is_well_formed` could be false. `BenchmarkPass::is_well_formed` is an
  invariant of the private `count`, which increments `attempts` and exactly one
  of the four outcome counters on every call, and `!passes.is_empty()` held
  because all three scenarios push a pass unconditionally before any early
  return.

  What that hid is one early return, two lines below its own pass:
  `conditional_append_under_contention` returns as soon as the boundary seed
  fails to land, so the **contended pass — the entire measurement — is absent
  rather than zero**, and the run reports as fine. An adapter author tracking
  `BENCH` lines across releases sees the number vanish, not a failure, and the
  difference between *contention produced no rejections* and *contention never
  happened* is exactly what the record was built to preserve.

  A record now carries the passes its scenario owes, and the declaration is
  pinned from both sides so that it cannot be filled in by something with
  nothing to do with the run: `push` aborts on a label the scenario did not
  declare, so a scenario cannot narrow the list to what it reaches on its
  unhappy path, and `report` aborts on an owed label that never arrived, so it
  cannot pad it either. `tests/memory_benchmarks.rs` drives the early return
  through a fixture whose first append is armed to violate.

  Additive: `BenchmarkRecord::new` and `push` are private, so no caller could
  construct a record, and `passes`, `pass`, `scenario`, `summary` and
  `is_well_formed` all keep their signatures. Still no threshold, at any budget
  — an incomplete run is not a slow one (CF-34).

### Removed

- **`happenstance-sqlite` no longer re-exports `tokio`.** It did, briefly and
  unreleased. `tokio::task::JoinError` and `tokio::runtime::TryCurrentError` are
  variants of this crate's error enums, so `tokio` qualified for the set on the
  arithmetic above — but this crate takes it at `features = ["rt"]`, so
  `happenstance_sqlite::tokio` was a **partial** `tokio`, with no `macros`, no
  `rt-multi-thread` and no `time`. A consumer who reached the type through that
  path and then wrote `#[tokio::main]` got an `error[E0433]` *further* from its
  cause than the mismatch the re-export was there to prevent, which makes it a
  longer route to the type rather than a shorter one.

  **If you match on `JoinError` or `TryCurrentError`, add `tokio = "1"` to your
  own manifest.** Cargo unifies it with this crate's for any semver-compatible
  requirement, so type identity survives for every consumer who already had a
  `tokio` line; a consumer who pins a different *major* gets the
  two-types-that-print-identically failure, and `cargo tree -d` names it. The
  omission is fenced by a `compile_fail,E0433` doctest on the old path
  (`crates/happenstance-sqlite/src/lib.rs:158`), so re-adding the re-export
  turns a test red rather than passing unnoticed.

### Changed

- **A conditional append against `happenstance-postgres` that loses a
  serialisation fight is now retried with backoff rather than with a bare
  budget.** A conditional append runs `SERIALIZABLE`, so two whose predicates
  overlap are adjudicated at commit and one is aborted with `40001`. The adapter
  re-runs the loser up to `SERIALISATION_ATTEMPTS` times, and until this release
  it re-ran them immediately — a budget with no spacing, which is a count of
  attempts rather than a mechanism for resolving contention, because every
  contender retries in lockstep. The wait is now exponential, capped at 64 ms,
  and **fully jittered**: uniform in `[0, ceiling]` rather than `ceiling ± a
  bit`, which is the arm that actually decorrelates a herd.

  What a caller budgets for: up to eight serial round trips and roughly a
  quarter second of waiting, paid **only** by a writer already losing a
  serialisation fight. An uncontended append pays nothing.

  Recorded here because nothing else recorded it. The mechanism landed three
  hours before the `0.2.0` certification review was written, and a search for
  `backoff` or `jitter` across this file, `SESSION-DECISIONS-0.2.0.md`,
  `HANDOVER.md` and the review itself returned **zero hits in all four** — a
  user-visible latency change with no entry in any ledger.

- **The `docs.rs configuration (nightly)` gate step covers all seven
  publishable crates**, and covered three until now.
  cfg nobody sets except docs.rs, which builds *after* publication — so its whole
  argument is that the failure is unfixable afterwards, and it was not covering
  two of the artifacts it would be unfixable for. `happenstance-cloudflare` gets
  its own step, because its manifest sets `default-target =
  "wasm32-unknown-unknown"` and docs.rs renders it for that target and no other.

- **`cargo xtask lints` holds `RUNBOOK.md`'s clause ledgers against
  `spec/SPECIFICATION.md` §7.2.** The provisional and deferred ledgers must name
  exactly the clauses marked that way, in both directions, with every provisional
  group naming an owning phase. Phase 12's exit criteria audit those tables
  against `spec-trace` rather than against prose; this is what makes that a check
  rather than a pass somebody did, on a ledger that has been wrong in both
  directions twice without anything noticing.

- **`nothing_below_an_observed_position_appears_later`'s schedule** (ES-10,
  CF-13). The rule's name, its assertions and the clause it checks are all
  unchanged; what changed is how it drives the two writers. It used to poll them
  `A, B, B, A` — two polls each — and that made its discriminating power depend
  on something no fixture can express: how many polls the adapter's `append`
  needs. ADR-0013 recorded the gap when it lifted ES-10 to `[FROZEN]`, and
  `spec/SPECIFICATION.md` names the instrument that would settle it and assigns
  it to phase 10.

  **The instrument was built and it fired.** `PollPaddedPositionStore` is
  `PreCommitPositionStore` — positions allocated outside the transaction, which
  is what Postgres does by default — with its `append` padded by one extra
  `Pending`. Identical defect, one more poll. Under the old schedule it **passed**
  the rule.

  The padding is measured rather than chosen, which is what ADR-0013 waited for:
  *"an author choosing n is the reference-store failure mode with one more step —
  so the calibration waits for an adapter with real I/O."*
  `happenstance-postgres`'s `append` measures at **3 polls** against a live
  PostgreSQL 17.10 (`crates/happenstance-postgres/tests/poll_shape.rs`), the
  unpadded mutant needs 2, so the padding is 1 — and 3 is the number the
  specification names when it says a store needing three polls slips the window.

  The new schedule polls the slow writer **once**, to take its number, then
  drives the fast writer **to completion** rather than counting polls at it. That
  asks for the thing the rule needs — the fast writer has committed — instead of
  a proxy that happened to imply it on adapters suspending exactly once. Every
  in-tree adapter still passes; `PreCommitPositionStore` and
  `PollPaddedPositionStore` both now fail it.

  ES-10 is untouched and still `[FROZEN]`, as the clause pre-authorises: where a
  rule cannot detect a defect the clause forbids, the rule is what gives.

  **A second limitation is now recorded and is not fixed by this.** An adapter
  whose `append` hands its work to a runtime advances *off-poll*, so no
  poll-based schedule controls when its transaction commits. The same
  `poll_shape.rs` measurement shows it: 3 polls at a one-millisecond cadence,
  25,096 in a tight loop. `happenstance-postgres` is that shape, and a
  deliberately naive arm of it — the shipped store with the visibility predicate
  removed — passes this rule even after the change, while a hand-built probe in
  that crate catches it in one line. That is a different limitation from the poll
  count, it belongs to ADR-0024, and it is written down rather than absorbed.

- **BREAKING (`happenstance-testkit`, `proptest` feature): `Op::Read` carries
  `#[non_exhaustive]`, so it can be matched downstream but not built.** This
  settles the question the `to` entry below left open in terms — *"whether the
  variant should also carry `#[non_exhaustive]` … is deliberately not settled
  here; it belongs with the crate's public surface at first publish"*. This is
  that publish, and the answer is yes.

  The evidence is the entry below rather than a preference. `Op::Read` mirrors
  `ReadOptions` option-for-option; `ReadOptions` is `#[non_exhaustive]` and grew
  `to` at phase 4 without breaking anyone, while this variant grew the same
  field and broke every downstream construction and struct pattern. `limit`'s
  own documentation already names the next widening (VT-28), so the hole was
  left open with the next break visible through it.

  **The attribute is on the variant, not on `Op`, and that distinction is the
  reason it is defensible.** `standards/rust/13-sealing-and-exhaustiveness.md`'s
  RS-13-5 forbids `#[non_exhaustive]` on an enum designed not to grow, because
  it costs every downstream `match` a `_ =>` arm forever and permanently stops
  the compiler reporting a variant somebody forgot. `Op` is exactly such an
  enum — its own documentation argues a fourth variant out of existence — and it
  carries no attribute, so a downstream `match` over the three stays exhaustive
  and still breaks the day a fourth arrives. Variant-level costs a `..` in one
  arm and buys field additivity.

  What breaks: a downstream `Op::Read { … }` construction is now
  `error[E0639]`, and a downstream struct pattern must carry `..`. Neither
  affects matching or field access. There is **no** constructor to replace the
  struct expression, deliberately: nobody has been shown to build an `Op` by
  hand, and the generator is the only thing that ever has. If that turns out to
  be wrong the constructor is additive and can arrive at any minor.

  The seal is compiled rather than asserted, and it had to be compiled
  *downstream* — `#[non_exhaustive]` is inert inside the crate that defines it,
  so no test in `happenstance-testkit` can fail this. It lives in
  `happenstance-sqlite`, the first crate downstream of the testkit that mounts
  the model family, as a `compile_fail` doctest paired with a twin that must
  compile — the same pairing `happenstance-testkit` already uses for
  `happenstance_core`'s `Query::Items`, and for the same measured reason: a bare
  `compile_fail` passes when the snippet fails to compile for *any* reason. The
  block was additionally compiled as an ordinary test to confirm `E0639` is the
  only error it produces.

- **BREAKING (`happenstance-cloudflare`): `StringifiedThrow` is `pub(crate)`,
  and the crate root's invitation to reach for it is withdrawn with it.** Both
  of the type's roles are satisfied by a private type — it is the recorded
  alternative to `JsThrow`, and it is `the_probe_is_not_vacuous`'s positive
  control, the `Send` type without which the whole `!Send` probe module would
  also pass if the probe were simply broken. Nothing in the workspace ever
  consumed it as a caller would, so the evidence for a public audience does not
  exist rather than being outweighed. The crate holds a `0.0.0` placeholder on
  the registry, which is not a predecessor because nothing was ever under it, so
  this is the one release at which withdrawing the name costs nobody anything.

  **Four rendered doctests went with the `pub` and are not replaced in kind.**
  Two proved the struct literal unbuildable downstream and two that the field
  could not be assigned on a value already held. Both facts survive and both are
  subsumed: a caller who cannot name the type cannot reach either seal. What
  replaces them is one pair proving the *new* seal — naming the type through its
  module path is `error[E0603]`, and a twin naming `JsThrow` on the same path
  must compile. The re-export half needs no test, because a `pub use` of a
  `pub(crate)` item is `error[E0365]`: the compiler will not let the two edits
  drift apart.

  **The consequence the brief did not name, recorded rather than suppressed.**
  Withdrawing the `pub` made the type dead code outside a test build, and
  `-D warnings` said so at once. Its two remaining users are not even in the
  same configuration: the host `cfg(test)` build reaches the *type* (the `Send`
  probe names it) and none of its methods, while the methods are called only by
  `js.rs`'s own `#[cfg(all(test, target_arch = "wasm32"))]` tests. So the two
  `allow`s are gated differently — `not(test)` on the type,
  `not(all(test, target_arch = "wasm32"))` on the impl — each staying live in
  the configuration that can actually perform the check. `#[cfg(test)]` on the
  type would have been tidier and is the wrong answer: it would make ES-6's
  recorded alternative absent from the artefact the crate ships, leaving one arm
  of the fork in the binary and one in the test profile.

  **`StringifiedThrow::message` and `StringifiedThrow::new` are removed, and
  finding them is an argument for the change rather than a cost of it.** Both
  were `pub` methods on a `pub` type, which is a configuration in which
  `dead_code` can never fire — an exported item always has a hypothetical
  caller. Narrowing the type made the compiler look, and neither had a real one
  in any crate, any test or either target. `message` was the read half of the
  field seal and its justification was written in terms of a caller, which is
  precisely who this change withdrew; `new` was `from_throw`'s operation one
  input earlier and nothing ever reached for it. `Display` reads the field
  rather than the accessor, so the type still renders its text and the ES-6
  comparison is undamaged. Keeping them behind the `allow` would have made that
  attribute say "the users are in another configuration" about two items that
  had users in none.

- **`Codec` gains `reads_tag`, a defaulted method by which a codec declares
  which tags it can decode.** Additive — no implementor breaks, and a codec that
  says nothing behaves exactly as before. It settles what `Codec`'s own page
  recorded as an open question: until now a tag written by a codec outside this
  crate was a dead end, because `decode_event` resolved a foreign tag through a
  fixed chain naming three concrete types and no build could grow a fourth.

  **The shape of the repair is narrower than a registry, and the documentation
  says so rather than implying otherwise.** The orphan rule means nobody outside
  `happenstance` can override the method for `Json`, `Postcard` or `Cbor`. So
  the migration this serves is *"my codec also reads the tag I used to write"* —
  a rename, or one codec that knows several encodings. The migration it does
  **not** serve is *"I switched to `Json` and expect my history back"*: that
  build still gets `CodecError::UnknownTag`, and should, because nothing in it
  knows how those bytes were written. A registry would have answered both and
  costs global mutable state, an initialisation order, and a log that reads
  differently depending on what has been registered yet. Sealing the trait
  stays open and is the cheaper answer if no fourth codec ever appears.

  **A wrong override cannot lock a codec out of its own log.** `decode_event`
  checks `tag == C::TAG` before consulting the method, so `reads_tag` can only
  widen. The obvious mistake — writing `tag == "myapp"` and dropping the
  `|| tag == Self::TAG` — would otherwise produce a codec that reads its
  predecessor's events and not its own, which is a defect that surfaces on the
  *second* deployment rather than the one that introduced it.

  Two tests hold this, and each rejects a different wrong implementation,
  verified by building both: `a_codec_that_claims_a_foreign_tag_reads_it` goes
  red when the method is added to the trait and never consulted on the decode
  path — a version that compiles, documents a seam and satisfies every prose
  check — and `an_override_that_forgets_its_own_tag_still_reads_what_it_wrote`
  goes red when `reads_tag` is consulted *instead of* the own-tag check rather
  than after it. Neither fails against the other's defect.

  `a_codec_of_your_own_writes_a_tag_no_other_codec_can_read` **survives this
  change**, and its own documentation previously said it would not — it claimed
  to fail "under every option on the table", which was true of a registry and
  false of a per-codec method. Corrected in place rather than deleted, because
  the reason it survives is exactly the thing a reader needs to understand about
  what landed.

- **BREAKING (`happenstance`): `commit` and `commit_with` return
  `CommandOutcome`, which has two success shapes.** A decision that produces no
  events is `CommandOutcome::Nothing` and is a **success**. Until now an empty
  `Vec` from the closure reached `EventStore::append`, which refuses an empty
  batch (ES-20), so the commonest shape of an idempotent command — *"already
  done, nothing to add"* — came back as `CommandError::Append` carrying
  `AppendError::NoEvents`. A caller had to know that one variant of one store
  error meant *your decision was fine* and every other meant *your store is
  not*.

  An enum rather than an `Option` or a field, because it puts the choice at
  compile time on every call site, which is where the bug it catches lives:
  forgetting to `push` into the decided `Vec` has no local symptom, and the
  command returns `Ok` with the events simply absent. It carries no
  `#[non_exhaustive]`, deliberately — RS-13-5's argument, since a command either
  appended or it did not.

  Migration: `let done = commit(…).await?;` followed by `done.attempts` becomes
  `done.committed().expect(…)` or, better, a `match` that names the second arm.
  ES-20 is untouched: the store still refuses an empty batch, and what changed
  is that a *decision* no longer routes through it.

- **BREAKING (`happenstance`): a decided event that does not match the boundary
  it was decided on is refused, as `CommandError::OutsideBoundary`.** Nothing is
  appended; the check runs after the closure returns and before the single
  irreversible act, and reuses `Query::matches` rather than inventing a second
  vocabulary for *"is this event in this boundary"*.

  **The lost update this forbids.** The append condition guards the query the
  decision was read on. An event that does not match that query is not in the
  set the condition protects, so the next command over the same boundary reads a
  log without it, decides as though it never happened, and its own condition is
  satisfied. Both commands return `Ok` and the invariant they shared is gone,
  with nothing failing anywhere.

  The shape is ordinary rather than exotic — an event type whose `tags()`
  returns `Tags::empty()` inside a model with a real scope produces it on the
  first append — and **two of this crate's own rendered doctests taught exactly
  that spelling**. Both are repaired: `DecisionModel`'s example now carries the
  course tag its boundary is scoped by, and the tuple-boundary example in
  `composition` carries both members' tags, which is what makes a composite
  boundary mean anything.

  What it does not catch, stated on the variant rather than left to be
  discovered: `Query::Items` matches on **any** item, so on a composite boundary
  an event matching one member satisfies the check even if it belongs to
  another's scope. That is the union grain of the derived query rather than a
  gap in the check, and closing it means asking which *member* an event belongs
  to — which a boundary does not currently say.

  Each of the two changes above is held by a test verified against its own wrong
  implementation: deleting the early return fails
  `a_decision_that_emits_nothing_is_a_success` and nothing else, and deleting the
  scope check fails
  `an_event_outside_its_boundary_is_refused_and_nothing_is_appended` and nothing
  else. The first also asserts that **nothing was appended**, because a repair
  that returned `Nothing` after submitting an empty batch would satisfy the
  headline and change nothing.

- **BREAKING in practice (`happenstance-testkit`): every mounted suite emits
  `every_declined_capability_is_stated_by_this_fixture`, and a fixture that
  inherits a declension now fails it.** CF-18 requires a declined capability to
  be reported with the fixture's *stated* reason, and until now nothing outside
  this repository could observe that: a skipped rule is a test that **passes**,
  libtest discards a passing test's stdout, and exactly one CI in the world
  passes `--show-output`. The machine-checked half was a meta-test in this
  crate's own `tests/`, which never runs in an adapter's CI.

  **What it asserts is not what the brief proposed.** *"Fail if a capability is
  declined without a stated reason"* describes a state that cannot be
  constructed — `Capability::declined` refuses an empty reason and `SUPPORTED`
  *is* the absence of one — so a check written that way would pass on every
  fixture that will ever exist. The real gap is **declension by inheritance**:
  five capabilities default to a declension whose words are the testkit's, so a
  fixture that says nothing prints this crate's prose in an adapter's CI log as
  though it were that adapter's account of its own store.

  Those five default reasons are now named public constants —
  `UNSTATED_MID_BATCH_FAULT`, `UNSTATED_READ_FAULT`,
  `UNSTATED_PROJECTION_SECOND_HANDLE`, `UNSTATED_RESET_REFUSAL`,
  `UNSTATED_COMMIT_FAULT` — so an author can read exactly what their silence
  says. The trait defaults are unchanged in wording; they now point at the
  constants instead of repeating them.

  **It runs on `wasm32` as well**, which the costing expected to have to give
  up. The check is emitted by the *suite macro* rather than by the emitter,
  because CF-23 makes the emitter the caller's and a third-party emitter would
  drop it silently — but a plain `#[test]` is neither run nor listed by
  `wasm-bindgen-test-runner`. A `cfg_attr` pair solves it: a false predicate is
  stripped before name resolution, so `::wasm_bindgen_test` is never resolved on
  a native build and no native adapter gains a dependency, while a `wasm32`
  build gets `#[wasm_bindgen_test]` and the adapter already has that crate
  because `__emit_wasm` names it.

  **Two in-tree fixtures failed it on the commit that added it**, which is the
  evidence it can fail at all. `MemoryFixture` — the reference implementation,
  the one an adapter author copies — inherited `MID_BATCH_FAULT`, three lines
  below its own comment arguing that *"a capability nobody mentions is a
  capability nobody thinks about"*. `PostgresFixture` inherited `READ_FAULT`
  while being the one adapter for which the inherited sentence is **false**:
  `PgReadStream` `FETCH`es a server-side cursor per chunk, so there is a real
  fetch between two pages and a real place to inject a fault. Its declension now
  says so, names the injection (`pg_terminate_backend` on the reader's own
  backend, or closing the cursor beneath it) and says that building it is phase
  10's remainder. Four testkit-internal fixtures were silent too and now state
  their own reasons.

  It does **not** judge whether a stated reason is good — `"n/a"` passes.
  Nothing mechanical separates a considered account from a plausible one, and a
  check that tried would be a style gate wearing a conformance rule's clothes.

  Migration: if your fixture declines `MID_BATCH_FAULT`, `READ_FAULT`,
  `RESET_REFUSAL`, `COMMIT_FAULT`, or a `ProjectionFixture`'s `SECOND_HANDLE`
  by saying nothing, write the constant with your store's own reason. The
  failure message says which capabilities and why.

- **The crate's front page now names every emitter it ships, says they are
  `#[doc(hidden)]`, and says what that costs.** CF-23 `[FROZEN]` makes the
  per-test wrapper an adapter-supplied parameter; the `__emit_*` macros are the
  only concrete instances of that parameter anyone has, and
  `crates/happenstance-cloudflare/tests/durable_object_conformance.rs` is the
  in-tree proof that the cross-crate reach is load-bearing. The page's table
  carried three rows — the event-store family's — while twelve emitters existed
  across four families, and the paragraph above it said *"Three emitters ship"*.
  An author writing a model, benchmark or concurrency harness on anything but
  the default runtime had no rendered name to write, and `#[doc(hidden)]` meant
  searching the API for one returned nothing.

  The table is now the count, in the shape the concurrency module page already
  uses, and the page discloses the attribute in both directions: these names do
  not appear on docs.rs, and `#[doc(hidden)]` is the marker `cargo-semver-checks`
  uses to exclude an item — so the one instrument in this repository that would
  report a rename of `__emit_wasm` as breaking is the instrument the attribute
  switches off. Whether the names are a *promise* is stated as open rather than
  answered: §6.6 governs rule addition, rule meaning-change and the version key
  and says nothing about the emitters. The argument for both arms is in
  `.kb/_intake/remediation-2026-09-04-briefs/emitter-surface-stability.md`.

  `crates/happenstance-testkit/tests/emitter_surface.rs` is the instrument, and
  it is a generalisation rather than an invention: the same bijection existed for
  one family's module page in `tests/memory_concurrency_conformance.rs`, written
  after that page said *"one"* while two shipped, and it read
  `src/concurrency.rs` and nothing else.

- **Every item path an exported `happenstance-testkit` macro expands to now goes
  through `__private`, and a check keeps it that way.** The onboarding page
  states the discipline as an absolute — the expansion *"never assumes what you
  have in scope"* — and the entry two releases below cites that sentence to
  classify a documentation change as not a MINOR event. It was two-thirds true.
  Twenty-two paths in four of the five suite macros reached past the module:
  `$crate::concurrency::ConcurrentFixture`, `$crate::bench::BenchmarkParams`,
  `$crate::block_on`, and each family's `rules` module.

  What that cost was not a caller writing a wrong path but a caller writing
  **none**. `happenstance_testkit::event_store_concurrency_conformance!(F::new());`
  is one line, and it compiled only while `$crate::concurrency::ConcurrentFixture`
  resolved — so moving `ConcurrentFixture` to the crate root, demoting
  `pub mod concurrency` to private with selective re-exports, or relocating
  `BenchmarkParams` was a **major** break of this crate that broke one-line
  callers, and `cargo-semver-checks` could not see it: it reads item paths, not
  macro bodies. Widening `__private` is additive and is what makes those
  relocations cheap again.

  The same rule was broken in the other direction one file over, and is fixed
  with it: `require_read_through!` named `ProjectionProbe` bare, so it resolved
  against `projection.rs`'s own imports rather than against the expansion site.
  It is not exported, so it was latent — but that module's own header argues
  these three helper macros get copied per family, and the copy is where a bare
  path becomes an `error[E0405]` inside a macro the author did not write.

  `crates/happenstance-testkit/tests/macro_expansion_paths.rs` is the instrument.
  Macro names stay exempt and the exemption is mechanical rather than a
  judgement: `macro_rules!` lives in a flat crate-root textual namespace, so
  `$crate::__private::__emit_tokio` does not exist and cannot be made to. What
  those emitter names promise is a separate, open question.

- **`ProjectionProbe::probe_read_through`'s page now records the adapter shape
  it cannot serve.** Documentation only, on an item behind `conformance`, which
  makes no semver promise; the signature is untouched and is not this entry's to
  move.

  The method is synchronous, infallible, and takes `&Self::Batch`. Every store
  that has ever declared `READS_THROUGH_BATCH = true` in this workspace answers
  from an in-process map or a buffer; the one adapter that has run the projection
  suite declares `false`. That looked like scarcity. It is structural: a batch
  that *is* an open transaction needs `&mut` to issue a statement — `sqlx`'s
  `Executor for &mut Transaction` — and `.await` because the statement is I/O,
  and the declaration supplies neither. Two `compile_fail` doctests pin the
  halves separately, at `E0596` and `E0728`.

  `crates/happenstance-core/tests/probe_live_transaction_shape.rs` runs the three
  bodies that remain against a store whose batch is a transaction: declining the
  capability states something false about the store and takes the read-through
  rule as a reported skip; answering from committed state returns `None` for a
  row the transaction can see; blocking on the future panics with *"Cannot start
  a runtime from within a runtime"*, because the suite always calls the probe
  from inside one.

  This matters to `spec/SPECIFICATION.md` §4's PS-2, which is `[FROZEN]` and
  names a live-transaction adapter as the unbuilt end of the batch-shape axis,
  and to ADR-0036, which reads that end's absence as nobody having got to it.
  Both stand; what is added is a cause. The section and the declaration are
  pinned to each other by a test, so a signature that moves takes the page with
  it.

- **`DomainEvent::tags` now says what its totality costs, and carries the
  example that pays it.** Documentation only; the signature is untouched.

  The method returns `Tags` and cannot fail, and `Tags` has no infallible
  constructor from strings — `Tag::key_value` refuses an empty value, a value
  past the length ceiling, and a set of control and bidirectional formatting
  characters. So an identifier that arrived as a `String` cannot become a tag
  inside `tags`: there is no `Result` for a `?`, and the route left is an
  `expect` on the write path, inside `commit`, after the decision has been
  taken. The method carried one line of documentation; its sibling
  `DecisionModel::scope` carried four for the opposite choice, and every one of
  the eight rendered examples of `tags` was `Tags::empty()` — the one case where
  the totality is free.

  The page now names the cost and the resolution — hold the validated `Tag` on
  your identifier type, pay the `?` in that type's constructor, and `.collect()`
  through the infallible `FromIterator<Tag> for Tags` — and a compiled
  `# Examples` fence shows it, refusal included.

  **Whether the signature should be fallible is not settled here** and is not
  this change's to settle: `.kb/open-questions/d-1-the-validated-type-has-no-total-path.md`
  is accepted and open. What this repairs is the half that needed no decision —
  the residual was undocumented on the rendered surface.

- **`run_projection`'s page now prices its one knob and states what an operator
  can see while it runs.** Documentation only, on items behind
  `unstable-projection` that make no semver promise.

  `chunk: NonZeroUsize` had no specification beyond its declaration: the page
  named it once, as the unit of the buffer, and the doctest supplied `64` with
  no reason. The new *Choosing `chunk`* section now says what moves in each direction — one
  transaction per event at the small end; at the large end a write set holding
  every application since the last commit, which for `SqliteProjectionStore` is
  an owned statement list, plus more work re-read on a restart because a failed
  chunk is discarded whole. It also says the number has no default and no named
  type where its sibling `Retry` has both, that this is a gap rather than a
  position, and that what settles it is a measurement in `experiments/` that
  nobody has run.

  *What can be seen while it runs* says the thing the page never did: there is
  no callback, no channel and no `tracing`, `Progressed` is returned once at the
  end, and a rebuild over a large log is indistinguishable from a hang unless a
  second handle polls `ProjectionStore::checkpoint`. That is the page's own
  recommended rebuild workflow, and it was silent about being silent.

  Neither gap is repaired in code, and both repairs stay free: ADR-0036 records
  the semver exemption these items carry, so a named type for `chunk` and an
  observed entry point cost the same after `0.2.0` as before it. Both belong to
  the projection-store freeze. What the exemption does not buy is silence on the
  page, which is read today.

- **`Codec`'s page now states what the trait's unsealed-ness does not buy, and
  `CodecError::UnknownTag`'s says which of its two meanings a reader has.** No
  behaviour changed; what changed is that a documented promise stopped being
  half-stated.

  `Codec` is not sealed, and its page invites a codec of your own in as many
  words. Writing one works. *Reading* one back does not, past the moment a
  second codec is in play: an event is framed with the tag of the codec that
  wrote it, and a foreign tag is resolved against a fixed chain of `Json`,
  `Postcard` and `Cbor`. A tag answering to none of them is `UnknownTag`, and
  for a codec outside this crate there is no registration seam, so no build can
  ever resolve it except one already reading with that codec. An application on
  its own codec that later adopts `Json` reads every historical event as
  `UnknownTag` — an empty fold, and an append condition matching nothing.

  `UnknownTag`'s page previously said the refusal *"means exactly one thing: a
  tag was written and this build cannot honour it"*, which is true of the three
  built-ins — where the repair is one feature flag — and permanently untrue of
  a third-party tag. Both pages now separate the two, and `commit_with`, whose
  title offers a codec of your own, points at the section.

  **Whether the limit is repaired is not settled here.** A defaulted resolution
  method on `Codec`, a registry, or sealing the trait and withdrawing the
  invitation each cost a caller something different; the first two are additive
  on a published trait and the third is breaking, which is why the choice
  belongs before `0.2.0` and to an ADR rather than to this change.
  `crates/happenstance/tests/codec_extension_point.rs` pins today's behaviour so
  whichever option lands has one place that has to move.

- **BREAKING (`happenstance-cloudflare`): `StringifiedThrow::message` is no
  longer a public field. It is read through `StringifiedThrow::message()`, and
  the type can no longer be built by a caller at all.** Free today and only
  today: the crate holds a `0.0.0` placeholder on the registry, so no released
  version carries either shape, and the `0.2.0` release it is deferred past is
  where both become permanent.

  It was the one error type in the five publishable crates a caller could mint
  *and* mutate, and it carries the classifier `is_constraint_violation()`, which
  is a substring test over that same field. So the classification was a function
  of caller-controlled state, and one value could give three answers with no
  boundary crossed:

  ```text
  let mut throw = StringifiedThrow { message: "connection reset by peer".into() };
  throw.is_constraint_violation();   // false
  throw.message = "UNIQUE constraint failed: event.position".into();
  throw.is_constraint_violation();   // true
  ```

  What that costs is not the classifier: it is a DCB command loop reading a
  transport fault as a lost append condition, retrying a decision the store
  never refused, and succeeding — a successful conditional write that nothing
  ever justified, which is the failure mode DCB exists to make impossible.
  `JsThrow` beside it has had a private field since it was written; this is the
  same decision at the same boundary.

  `#[non_exhaustive]` was considered and is deliberately **not** what landed. It
  blocks the struct literal and forces `..` in a pattern, and does nothing to an
  assignment on a value a caller already holds — so it would have closed the
  semver half and left the classifier hazard exactly where it was. Two
  `compile_fail` doctests, each with a compiling twin that differs by one
  expression, now hold both halves.

  What is **not** settled here, and is staged as a brief in `.kb/_intake/`:
  whether this type should be public at all. Its two in-crate roles are the
  recorded ES-6 alternative and the positive control the `!Send` probes need,
  and neither needs a consumer.
- **An append through a `happenstance-sqlite` handle the file has outgrown is
  refused, and there is a new error variant to say so:
  `SqliteEventStoreError::IdentityMoved`.** `remint_identity`'s documented
  procedure says to run it *"with nothing else holding the database open"*, and
  nothing enforced it. A handle reads the database's incarnation once, at
  construction, so a handle that outlives a re-mint — a surviving handle from
  before an in-place restore, or a health check that reopened the store early —
  went on minting `EventId`s under the incarnation that was retired. Nothing
  errored locally; the collision surfaced only when a replication peer saw the
  same `(StoreId, SequencePosition)` twice, and by then its dedup had dropped
  real facts.

  VT-6 permits mint-once *only if* an adapter can detect that its state was
  restored or cloned, **or** the deployment is documented to invoke the
  re-mint — and this adapter takes the second branch, so the procedure is the
  half of the permission it rests on. The check reads the file's own incarnation
  inside the append transaction, under the lock the writer already holds, and
  compares it with the handle's. It is one indexed lookup on a four-row
  `WITHOUT ROWID` table.

  A second stale-handle bug goes with it, one field over: an append now also
  refuses with `UnsupportedSchemaVersion` if a newer build migrated the file
  while this handle was open.

  Guarding inside `remint_identity` was rejected rather than skipped: a
  process-wide open-path registry needs a canonical path key that symlinks,
  hardlinks, `file:` URIs, UNC paths and two paths to one inode all defeat, and
  it would see nothing at all when the re-mint is another process. The check
  where the write is covers both.
- **A `happenstance-sqlite` read page is bounded in bytes as well as in rows,
  and it stops holding the connection across the whole page.** `PAGE_SIZE = 512`
  was the only knob over both, and it is a **row count**, which bounds neither.

  **Residency.** A row is not a bounded quantity: each one owns its `data`, up
  to `MAX_EVENT_DATA_LEN`, and its `metadata`, which this store does not bound
  at all. So a page bounded only in rows was bounded, in bytes, by SQLite's
  near-gigabyte blob limit rather than by anything this crate stated. One page
  of 512 events at the data ceiling peaked at **537,036,800 live bytes — 512.2
  MiB** — in one buffer before a single row reached the caller. An operator
  rebuilding a projection over large events, on a container capped below that,
  had the process killed with no diagnostic pointing at a read.

  `SqliteEventStore::MAX_PAGE_BYTES_PER_STATEMENT` is the new budget: **8 MiB**,
  eight maximal payloads, public so a caller can compute the bound and a test
  can compute the boundary. It is checked *after* each row is taken, so a page
  always makes progress — `metadata` is unbounded, so one row can exceed the
  whole budget by itself. A wide query is several statements merged, so the
  stated ceiling on one page is this number times `planned_statement_count`.

  **Lock hold.** `PAGE_SIZE`'s own doc said *"one `spawn_blocking` hop"* and the
  code took the connection mutex once and held it across the selectivity lookup,
  every statement of the plan, and the merge. Every `append` sharing the handle
  waited behind all of it: 640.7 ms held against 1.7 ms waited, a **371x**
  asymmetry, with the sharing appender's p50 untouched at 0.148 ms and its p99
  at 799.041 ms. Nothing in the median warned anyone. The connection is now
  taken once per statement, which is sound *because of* ADR-0011's ceiling and
  not in spite of it: every statement carries `position <= H`, so what commits
  between two of them is invisible to all of them.

  **What this does not do is pick a different number.** `PAGE_SIZE` is
  unchanged, and its doc no longer says *"a placeholder until it is measured"* —
  it has been measured, and the measurement refused to settle it: the aggregate
  lock hold over a replay scales as `1/PAGE` (2,929.2 s at 64 against 99.1 s at
  2,048) while residency scales linearly with it, so the two consequences are
  not co-optimisable by any value of one row count. Whether a read page should
  be budgeted in rows, in bytes, or by the caller is a decision that adds public
  surface, and a brief is staged in `.kb/_intake/`.
- **`happenstance-sqlite` plans a wide query about 33x faster, and the saving is
  taken with the write lock held.** Translating a query into SQL accumulated the
  query's distinct tags into a `Vec<String>` guarded by
  `if !wanted.contains(&tag)`, which is quadratic in that count — and the shape
  that reaches the quadratic is not a corner but **VT-23's own floor**: every
  store must evaluate at least 128 query items, and nothing bounds tags per
  item. At 128 items carrying this adapter's 128 tags apiece that is about 134
  million string comparisons before a single statement is prepared.

  It ran twice per operation: once per 512-row read page, so it multiplied by
  the page count of a replay; and once per append guard **inside `BEGIN
  IMMEDIATE`**, where a quarter-second of pure-Rust planning is a quarter-second
  every other writer waits. The accumulator is a `BTreeSet<&str>` now — sorted
  rather than hashed so the plan stays reproducible run to run, and borrowed
  rather than owned so the per-tag `String` goes too. Measured at 1.68 s against
  50 ms in a debug build; `experiments/shipped-append-condition-sql` measured
  40.1x in release, with the outputs asserted byte-identical before either was
  timed.

  A second, smaller dedup went with it: the per-item one was **dead work**, not
  merely quadratic. VT-16 `[FROZEN]` makes `Tags` canonical — sorted and
  deduplicated at construction — so the guard could never remove anything. Both
  callers of it are `O(1)` now, and a test holds the premise, because it is a
  premise about a type in another crate.

  No public surface moves: both functions are crate-private, and the outputs are
  identical by assertion rather than by argument.
- **`happenstance-sqlite` no longer has to wait for `happenstance-testkit` to
  publish first.** Its dev-dependency on the testkit inherited
  `[workspace.dependencies]`' `version = "0.2.0-alpha.1"`, and a dev-dependency
  carrying a version has to resolve from the registry at publish time. The
  testkit versions independently by design — that is CF-32 `[FROZEN]`, and this
  file's own header says to treat a minor bump there as breaking — so the next
  testkit-only bump would have blocked the next `happenstance-sqlite` release
  for a dependency no consumer of it ever sees.

  It now uses the path-only spelling `crates/happenstance/Cargo.toml` has used,
  with an eleven-line explanation, since NF-006. The published manifest carries
  no `happenstance-testkit` dev-dependency at all, which is what cargo does with
  a versionless one. Nothing changes for a consumer.

  The root `[workspace.dependencies]` line still carries the version, and it is
  load-bearing for nothing — every reference to the testkit in this workspace is
  a dev-dependency. Moving it instead would fix this once for every future
  adapter; `happenstance-cloudflare` carries the same spelling today. That
  choice is briefed, not taken.
- **BREAKING (`happenstance-sqlite`, `projection-store` feature):
  `SqliteBatch::push` takes `&'static str`, and the free-form spelling moved to
  `SqliteBatch::push_raw_sql`.** The batch is the only place in the workspace a
  consumer is handed a SQL-text seam, and the values flowing through it are
  exactly the bytes this library guarantees it does not inspect — ADR-0003 makes
  payloads opaque `Bytes`. So a statement `format!`-ed around an account name
  decoded out of an event payload compiled, read like the type-level doc
  invited, and was a SQL injection whose source was the event log. It commits
  inside the same `BEGIN IMMEDIATE` that advances the checkpoint, so a
  successful one is recorded as *progress*: nothing replays those events and
  nothing re-derives the corrupted rows.

  A paragraph would have been a control nothing enforces —
  `standards/rust/70-rustdoc-obligations.md`, RS-70-5: *"Nothing in the gate
  reads prose."* `&'static str` is the narrowest type that admits every
  statement written in source and refuses every statement assembled at run time,
  and a `compile_fail,E0308` doctest on `push` is what holds it. Every caller in
  this workspace — the crate's own two probe writers and
  `examples/transfers-on-sqlite` — already passed a literal and is untouched.

  `push_raw_sql` is the escape hatch, for the one case the narrower type cannot
  express: a statement whose *shape* is computed, of which an `IN (…)` list
  sized at run time is the honest example. It is separately named so that
  reaching for it is a decision.

  What this does **not** settle is the seam's final shape. ADR-0017 answered
  what the batch owns; whether the parameterised path should be a statement type
  minted by a macro rather than a bare `&'static str` belongs with whoever
  freezes `ProjectionStore` under PS-2, because a signature narrowed twice is
  worse than one narrowed once. A brief is staged in `.kb/_intake/`.
- **`SqliteEventStore::planned_statement_count` counts the real partition, so
  the number it returns for a query of wide items has changed.** The signature is
  untouched and the count is unchanged for every query whose items are narrow —
  which is every query any test in this workspace had built. For a query of 400
  items carrying 128 tags each it used to return `1`, and that one statement
  could not be prepared. It now returns the number of statements that will
  actually run.

  Anyone who had pinned the old number for a wide-tag query was pinning a plan
  the driver refuses. Whether this function continues to mean *"arms"* or is
  understood from here as *"the partition"*, and whether
  `MAX_QUERY_ARMS_PER_STATEMENT` stays public now that it is no longer the whole
  partition, are public-surface decisions deliberately not settled here; a brief
  for both is staged in `.kb/_intake/`.
- **BREAKING (`happenstance-testkit`, `proptest` feature): `Op::Read` gained a
  `to` field, and the model can now disagree about an upper bound.** The variant
  was documented as carrying *"every read option in play"* and carried four of
  five. `to` was the missing one, so the generator emitted no upper bound,
  `Model::apply` never called `.to(..)`, and the two `to` branches of
  `Model::select` were dead code — under a comment stating, correctly, that a
  model which ignores an option *"would agree with every implementation, which
  is the one thing a reference model must not do"*.

  It had agreed with three. `ToBoundIgnoredStore` (the options struct matched on
  the fields the adapter recognises), `ToIsExclusiveStore` and
  `BackwardsToIsAnUpperBoundStore` were all recorded as passing the model, and
  all three are rejected now without any of them changing. A fourth store was
  written for this release and exists only because the model can see it:
  `UnparenthesisedToPredicateStore`, `WHERE a OR b AND position <= ?` — the
  precedence bug the suite already registers for the *lower* bound, one bound
  over. Every rule that exercises `to` issues `Query::all()`, so no rule in the
  ninety can see it; the wrong outcome is a bounded backfill worker reading past
  its own window and re-delivering events the tail worker has already processed.

  What breaks: `Op` is reachable as `happenstance_testkit::model::Op` whenever
  the `proptest` feature is on, and adding a field to a struct-form variant of a
  `pub enum` with no `#[non_exhaustive]` breaks any downstream `match` written
  with a struct pattern, and any construction. `Op::Read { query, from,
  backwards, limit }` becomes `Op::Read { query, from, to, backwards, limit }`,
  with `to: Anchor::Unset` reproducing the old behaviour. Whether the variant
  should also carry `#[non_exhaustive]` — so that the *next* field is not a
  second break — is deliberately not settled here; it belongs with the crate's
  public surface at first publish, and a brief for it is staged in
  `.kb/_intake/`. **It was settled before this version left the tree: see the
  `#[non_exhaustive]` entry above, which takes the attribute and cites this
  paragraph as its evidence.**

  The `to` bound is generated weighted towards absent, four reads in five, and
  that weighting is measured rather than tidy: sampling it the way the other
  four options are sampled dilutes every combination of them, and the first
  version of the change lost `LimitPerItemStore` — a defect the model had
  rejected for three phases. `MODEL_COVERAGE` is what noticed.

### Fixed

- **The onboarding page's account of an adapter's feature graph was wrong
  outward and silent inward.** Outward, step 1 of *Writing a projection adapter
  from outside this workspace* told the reader that `conformance` *"implies no
  other feature — not `std`, not `memory`"*, while
  `crates/happenstance-core/Cargo.toml` says `conformance =
  ["unstable-projection"]` — and told them to write it inside `[dependencies]`,
  where `happenstance_core::ProjectionProbe`'s own recipe forwards it from a
  feature of the adapter's own crate. That is not a nicety: `unstable-projection`
  is the surface PS-3 holds exempt from semver, and Cargo's feature unification
  is global and additive, so the manifest the page prescribed handed it to every
  application downstream of that adapter. It was also the exact manifest
  `examples/outside-projection-adapter`'s own `tests/` was written to reject —
  *"the wrong implementation this rejects is the one that shipped"* — printed
  from the crate a stranger reads first.

  Inward, the page said nothing about the features its own dev-dependency turns
  on. Cargo does not unify a dev-dependency's features into `cargo build` and
  does unify them into `cargo test`, so an adapter's `src/` compiles against a
  larger `happenstance-core` whenever the suite is in the graph. The page now
  says so, says which command to run instead, and says who it bites: only an
  author who wrote `default-features = false` — the `no_std` or `wasm32`
  population CF-20 exists for — because otherwise `std` and `memory` are already
  theirs. That qualification is measured rather than reasoned. Adding a
  `MemoryEventStore` import to `examples/outside-projection-adapter`'s `src/`
  with `default-features = false` on its dependency gives
  `error[E0432]: unresolved import happenstance_core::MemoryEventStore` under
  `cargo build -p outside-projection-adapter` and a green
  `cargo test -p outside-projection-adapter --no-run`; without that flag both are
  green, and the first draft of this entry did not know it.

  `cargo xtask lint-pages` gains **`feature_cost_is_stated`**, and it derives
  every requirement rather than restating one. What `conformance` implies is read
  from the contract crate's manifest; the manifest the testkit's copy must
  prescribe is read from the port's own fence, the same fence
  `crates/happenstance-core/tests/projection_recipe.rs` holds to the gates
  `lib.rs` carries; and the dev-dependency's extra features are a set difference.
  The instrument for the outward half existed one crate over and had never been
  pointed at the copy.

- **The only copy-pasteable manifest `happenstance-testkit`'s rendered page
  publishes could not resolve against the registry.** Step 1 of *Writing a
  projection adapter from outside this workspace* asked for
  `happenstance-core = { version = "0.2", … }` and `happenstance-testkit = "0.2"`
  while `0.2.0-alpha.1` is the only version either crate has on crates.io. A
  requirement naming no pre-release never matches a pre-release version, so an
  adapter author who copied the block was told by `cargo` that no candidate
  matched — on the first screen of the extension surface. Both requirements now
  name the pre-release, and the page says why, so that the day a stable `0.2.0`
  ships and a caret becomes idiomatic again the reason is on the record rather
  than in a commit message.

  The second half is CF-30's, and CF-30 already conceded it: *"The testkit's
  documentation should say so; nothing checks that it does."* The
  recommendation to pin the testkit exactly — and the non-obvious reasoning
  that makes it right here, that Cargo does not resolve a non-root package's
  dev-dependencies at all, so the pin propagates to nobody — lived only in
  `crates/happenstance-testkit/README.md`, which `src/lib.rs` includes under
  `#![cfg_attr(doctest, …)]`. It compiled and reached no reader of docs.rs. It
  is now on the module page, where the fence it argues about is, and the fence
  asks for `"=0.2.0-alpha.1"` rather than a caret it disagrees with.

  `cargo xtask lint-pages` gains **`recipe_fence_resolves`**, which is the thing
  that was missing rather than the prose. It reads the requirement strings out of
  the page's own `toml` fences and compares them against the versions the
  manifests that own them declare — the workspace key for `happenstance-core`,
  the testkit's independent CF-32 key for itself — so the block moves when the
  version does. It does not call crates.io, for the reason its neighbours give:
  a gate step that needs the network fails on a train.

- **Every `Serialize` impl in `happenstance-core` deep-cloned the value it was
  handed; `SequencedEvent` did it twice.** No byte moved and no signature moved —
  the wire mirrors are private, inside `#[cfg(feature = "serde")] mod
  serde_impls`, and four golden vectors pin the encodings against the bytes the
  previous commit produced.

  Measured, on rustc 1.97.1, with the encoder's own allocations cancelled by a
  byte-identity control: encoding **one** 64-tag `SequencedEvent` to postcard
  cost **140 heap operations to produce 587 bytes**, of which **130 (93%) were
  transient clones that produced no output. It now costs 8.** At 128 tags —
  `SqliteEventStore::MAX_TAGS_PER_EVENT`, the only documented adapter ceiling in
  the workspace — it was 269 and is now 9. One 64-tag `QueryItem` was 139 and is
  now 8. The delta between the two tag regimes is **zero at 0, 1, 8, 32, 64 and
  128 tags in both postcard and serde_json**, where it was `t + 1` for `Event`
  and `2(t + 1)` for `SequencedEvent`.

  A sync runner encoding one batch at the crate's own floors — VT-24's 128 events
  by VT-22's 64 tags — did **16,640** transient allocations that produced no
  bytes. (AE-2 states 16,896, having used the *clone* cost `t + 2` where the
  measured *encode delta* is `t + 1`; the `Box<[Tag]>` allocation is in both arms
  and cancels.)

  The fix is serde's own idiom for an asymmetry the crate had not taken:
  `Deserialize` must produce owned values because it is turning bytes into a
  value, and `Serialize` must not, because it already has one. Five impls —
  `Event`, `SequencedEvent`, `QueryItem`, `Query`, `AppendCondition` — now build
  a borrowing mirror with the same `rename`, the same fields in the same order
  and the same payload routing.

  The table is `experiments/event-clone-allocations/results/clone-cost.md`, which
  keeps the before-rows. The regression guard is in the gate and reads the source
  rather than the behaviour, which is unusual and is the point: the mirrors are
  private, the bytes are unchanged, and the workspace forbids the `unsafe` a
  counting allocator needs, so no behavioural test in any format can tell the two
  shapes apart. Review was the only other instrument and it passed this five
  times.

- **`happenstance`'s crates.io front page claimed a feature parity three codec
  keys contradict.** Under `## Guarantees` it read *"Every feature this crate has
  is forwarded from `happenstance-core`, so the two cannot disagree about what
  `default-features = false` means"*, and `Cargo.toml` said the same thing a
  second time. `json`, `postcard` and `cbor` exist only here, each turning on a
  third-party dependency; `conformance` exists only in the contract crate; and
  `json` is in these defaults, so `default-features = false` drops a codec and a
  type here and nothing of the kind there.

  The sentence was false in exactly the way it declared impossible, and it costs
  the reader it was written for: an integrator auditing a minimal dependency
  graph, told there is nothing crate-specific to look at, who finds `serde_json`,
  `postcard` and `ciborium` at `cargo tree -e features`. `ciborium` is the sharp
  case, because the manifest records that its licence subtree was read against
  the workspace allowlist and could have refused.

  The divergence is correct and stays — ADR-0006 gave encoding to the typed
  layer, so the codecs belong here. Both pages now name what is local instead of
  denying that anything is, and `manifest_contract.rs` derives the set from both
  manifests, so a fourth codec cannot be added in silence. The impossibility
  clause is permitted again if the two feature tables are ever made identical.

- **`SendEventStore`'s and `SendProjectionStore`'s docs.rs pages told the reader
  to implement a different trait.** `trait_variant` rebuilds the derived trait
  with `..tr.clone()`, so `EventStore`'s and `ProjectionStore`'s trait-level doc
  blocks are rendered verbatim on the `Send` flavours as well. Three sentences
  written for the bare flavour therefore appeared, unchanged, on the page for the
  other one: *"This is the `!Send` flavour"*, *"implement `SendEventStore`
  instead"* — circular where it landed — and *"Bound on this trait, not
  `SendEventStore`"*, which is the inverse of ES-1's `[FROZEN]` binding rule on
  the very page an adapter author is routed to.

  The copying is not the bug and is not suppressed: the derived traits have no
  doc comment of their own, so `missing_docs` under `-D warnings` is the standing
  guard that the copying still happens, and hand-writing two blocks would give
  that up. What changed is the register. Both blocks now name each flavour
  instead of pointing at one, so a sentence is true on whichever page carries it.

  Two tests per derivation hold it: one rejects deixis — "this trait", "the one
  to use", "instead" — in any paragraph that draws the flavour distinction, and
  one requires both flavours to be named in link form, so the fix cannot
  degenerate into saying nothing.

- **`ProjectionProbe`'s published manifest recipe did not compile when
  followed.** Its `toml` fence wrote `happenstance-core = "…"` with no
  features, and every item the recipe sends an adapter author to implement or
  name — `ProjectionStore` first among them, then `Checkpoint`, `Authority`,
  `CommitError`, `ResetError` and `ProjectionId` — is behind
  `unstable-projection`, which is not in the default set. An adapter's port impl
  is unconditional in its own `src/`, so there was no way to work around it from
  the adapter side. The line now reads
  `happenstance-core = { version = "…", features = ["unstable-projection"] }`
  and says in one comment why the feature cannot be forwarded through the
  adapter's own `[features]` table the way `conformance` deliberately is.

  A `toml` fence is not a doctest — nothing in the gate compiles it — so
  `crates/happenstance-core/tests/projection_recipe.rs` now holds it, deriving
  each requirement from `lib.rs`'s own `#[cfg]` rather than restating it, so a
  feature renamed everywhere except the fence fails too.
- **The two non-vacuity reports in `happenstance-testkit`'s mutation-coverage
  binary each stated a property their table did not have, and both are now
  counted rather than asserted in prose.** No conformance rule was added and no
  adapter's build changes; what changes is whether the numbers an evaluator
  reads mean anything.

  `MODEL_COVERAGE`'s heading said thirty-nine `Agreed` rows and thirty-seven
  misses while the table held forty and thirty-eight. The same sentence had
  been stale by nineteen for several phases, was corrected earlier in the same
  wave, and drifted again by one inside the day when a mutant landed — because
  the meta-test walks the table row by row and asserts nothing about the
  sentence over it. `the_model_coverage_heading_counts_the_table` now asserts
  both numbers, deriving the count of conformant controls it subtracts from
  `REGISTRY` rather than writing it a second time.

  The caution over `REGISTRY` closed by telling a reviewer that no rule is
  covered by the shotgun mutant alone — the sentence a reviewer uses to stop
  checking, and false as written: `untagged_events_match_query_all` appears in
  exactly one `fails` list in the whole event-store registry, and it is
  `InnerJoinTagStore`'s. The paragraph now says what holds, and
  `the_shotgun_mutants_sole_coverage_is_pinned` requires an `expect` pin
  wherever that mutant is a rule's only evidence, so the day the rule acquires
  a second assertion the pin fails rather than its only registered evidence
  quietly becoming an anchor failure. The mutant is derived from the table as
  the broadest `fails` list and then checked against the store the paragraph
  names, so the two cannot come to be about different stores.
- **The concurrency family's conformant control is registered rather than
  conventional.** CF-5 is `[FROZEN]` and the event-store and projection
  families each assert that a conformant member is registered; the concurrency
  family identified its control by an empty `fails` list and a provenance
  paragraph. Deleting `LockedStore` outright — its row, its `for_each_racer!`
  entry, and the store and fixture in `racers.rs` — left all fifteen meta-tests
  green, which is CF-5's vacuity reintroduced in the one family whose rules are
  macro-emitted and have no `REGISTRY` row to fall back on.

  `Racer` now carries `kind`, `Declared::kind`'s twin, and the meta-test
  asserts both that a control is registered and that `kind` and an empty
  `fails` list agree in both directions. The field is deliberately not
  `fails.is_empty()`: an empty list is also what a disarmed mutant looks like,
  and this family documents its own rendezvous flakiness at length, so a
  control derived from emptiness would be manufactured by exactly the edit it
  exists to catch. Relabelling a real racer as the control is rejected by the
  run rather than by a cross-check — the store still commits sixty-four
  contenders where one may.
- **`happenstance-testkit`'s concurrency page no longer tells a runtime-free
  adapter it must bring `tokio`.** The module opened with *"One emitter ships
  rather than three"* while `__emit_concurrency_blocking` shipped 979 lines
  below it, giving the opposite reason for existing, and while this crate's own
  `tests/memory_concurrency_conformance.rs` exercised both.

  That paragraph is not a stale comment. It is the cost statement an adapter
  author reads before deciding whether to invoke the family: told the only
  wrapper is `#[tokio::test(flavor = "multi_thread")]`, an adapter with no
  runtime concludes that racing costs it `tokio` with `rt-multi-thread`. It
  does not — the blocking emitter needs nothing and races exactly as hard,
  because the parallelism is in `std::thread::scope` rather than in the
  runtime. The population that paid is the one the two-flavour design exists
  for, and they would have found out by reading a file they were never expected
  to open.

  The count is gone as a *claim*: the page carries a two-row table in the crate
  root's shape, whose rows are the count, and
  `the_concurrency_page_lists_every_emitter_it_ships` holds those rows to the
  `macro_rules!` definitions in the same file and refuses a spelled count
  returning to the page. A third emitter added without a row turns it red,
  which a written-out number cannot do — a number is falsified by an edit that
  never touches it, which is exactly how this one came to say "one". The two
  emitter names are also plain code font now rather than an intra-doc link to a
  `#[doc(hidden)]` item, matching the crate root's spelling of the same class of
  name.
- **Two conformance assertions printed a diagnosis they could not have, naming
  a `[FROZEN]` clause other than the one their reachable failure evidences.**
  Message text and one private helper's return type; no public signature moves,
  no rule is added or removed. One of the two rules is **tightened**, which is
  breaking in practice for a store that returns nothing from every read — pin
  `happenstance-testkit` exactly before taking it.

  `query_matching_nothing_yields_empty` printed *"a query with no matches must
  not error"*, and it could not fire on a store that errored: `read_ok` owns
  that half one layer down and panics first. The only way to reach it is a
  store that returned **events** — the widening case, which is exactly what its
  one registered mutant models. An author who interned event types, had their
  unknown-type clause dropped rather than refused, and met this rule was sent
  to check an error path that had never run. The message now names the widening
  and prints `positions_of(&found)`, and the rule gained the non-vacuity anchor
  its neighbours carry: a query for the type just appended must select it,
  because without that a store returning nothing from every read passed. That
  anchor is what `InnerJoinTagStore` now fails, and its `REGISTRY` row says so.

  `a_concurrent_reader_never_sees_a_partial_batch` folded a failed read into
  the same list it filled with part-written batch names and reported the whole
  list under ES-18. An adapter whose read transiently fails under contention —
  `SQLITE_BUSY` past the handler's ceiling, a pool with no reader slot, a 503
  from a one-shot HTTP backend — was told by name, with the clause id attached,
  that its `append` writes rows outside a transaction. `incomplete_batches` now
  returns a named pair and the rule asserts twice, in the shape
  `k_disjoint_boundaries_admit_exactly_k_commits` uses 260 lines above and for
  its stated reason: a single message describing two defects identifies
  neither. The read-failure assertion comes first, because a run whose reads
  failed says nothing about atomicity either way, and it reports **distinct**
  errors — a store that cannot be read at all yielded one line per polling pass
  and buried the count under nearly three thousand identical copies.
- **Three reader-facing surfaces promised a skip line that a stranger's default
  `cargo test` never shows.** `happenstance-testkit`'s crates.io front page, its
  docs.rs module page and `Capability::declined`'s own rustdoc each said the
  fixture's stated reason is printed. A skipped rule is a test that **passes**,
  and libtest discards a passing test's stdout — which `RuleOutcome::report`'s
  documentation had measured and stated exactly, twenty lines from the
  mechanism. Three surfaces asserted the opposite of what a fourth measured, and
  the three that were wrong are the only three a stranger reads.

  Measured against a fixture already in the tree: `cargo test -p
  happenstance-sqlite --test conformance` prints **zero** `SKIP` lines, and the
  same command with `-- --show-output` prints **three**. The named victim is not
  the adapter author — it is the person who chose that adapter on the strength
  of a README saying it passes the conformance suite, and who finds out when an
  acknowledged write is not there after a restart.

  All three now name `--show-output` beside the promise, and
  `a_promised_skip_line_names_the_flag_it_needs` requires the caveat wherever a
  surface puts printing next to *stated reason*. **This corrects the sentences
  and settles nothing else.** Whether CF-18's reporting obligation should be
  discharged by a mechanism a stranger's default run can observe, or whether the
  clause is narrowed to what libtest permits, is `[FROZEN]` and an ADR's — the
  argument is staged in `.kb/_intake/remediation-2026-09-04-briefs/`.

- **`happenstance-cloudflare` chunks a wide query instead of planning it as one
  statement SQLite cannot take.** `positions_matching` was an unbounded
  `.join(" UNION ")` with no `max_arms`, no chunk and no parameter budget
  anywhere in the crate: 1,000 query items became 1,000 terms of one compound
  `SELECT` against `SQLITE_MAX_COMPOUND_SELECT`'s 500, and 400 items carrying
  this store's own declared `tags_per_event` of 1,024 apiece bound 409,600
  parameters against `SQLITE_MAX_VARIABLE_NUMBER`'s 32,766. Both walls sit above
  shapes a conformant caller may build, and on the append path the failure would
  have arrived inside the turn as `AppendError::Store` carrying a raw driver
  string, with the caller's decision already taken.

  It is replaced by one entry point, `query_sql::chunks`, partitioning on both
  limits — and by one entry point only: keeping a second, unchunked spelling
  beside a chunked one is exactly how the sibling's write path stayed unchunked
  while its module doc claimed otherwise, and that note is why. Both callers
  merge: the append-condition guard folds the per-chunk maxima by `max`, which is
  exact because a guard is an inequality on the highest match; the read path
  merges pages.

  **The read merge diverges from the sibling deliberately.** It sorts,
  de-duplicates and truncates after *every* statement rather than after all of
  them, bounding resident rows at one page plus one chunk instead of
  `chunks x page`. A Durable Object is a single isolate with a real memory
  ceiling, and the incremental truncation is exact rather than approximate: a row
  already beyond the *n*-th position of a prefix of the chunks is beyond it in
  the full union too.

  One consequence worth stating, because it is observable: a row whose
  `position` column is not an integer at all now ends the read one step earlier
  on a multi-statement plan than on a single-statement one, because the merge
  has to order by it. A one-statement plan — every query any conformance rule
  builds — takes neither the sort nor that decode, and is byte-identical to the
  read this replaced.

  It is proven by execution rather than by arithmetic.
  `tests/wide_query_ceiling.rs` drives a query past each wall — 1,000 compound
  terms against a limit of 500, and 32,800 bound parameters against 32,766 —
  through `EventStore::read` and through an append-condition guard, against the
  real SQLite behind the `DurableObjectState` shape, and its first case is a
  control that hands this runtime the unpartitioned statement and watches the
  driver refuse it. Against the previous implementation six of its seven cases
  fail with SQLite's own *"too many terms in compound SELECT"* and *"too many
  SQL variables"*; the seventh is the control, which passes either way because
  it asserts a fact about the engine. The conformance suite cannot reach either
  wall — its widest query is 128 items at one tag each — so the target is
  registered in `xtask/src/proof.rs`'s `WASM_UNIT_TARGETS` and runs under
  `cargo xtask wasm-conformance`, in 0.35 s.
- **`happenstance-sqlite` no longer fails past `SQLITE_MAX_VARIABLE_NUMBER` on a
  wide query — on either path, and the append path is the one that held the write
  lock.** `query_sql::chunks` partitioned on item count alone, so a query of 400
  items — the crate's own chunk width, exactly — carrying `MAX_TAGS_PER_EVENT`
  tags apiece was planned as one statement binding 51,200 of SQLite's 32,766
  parameters. `Selectivity::read_for` was not partitioned at all: it accumulates
  every distinct tag of every multi-tag item across the *whole* query into one
  `IN (…)`, so 16,384 ordinary two-tag items reached the same wall with no wide
  item anywhere, and it reached it *first*, because it runs before the chunking
  on both callers.

  Both shapes are ones a conformant caller may construct — nothing in
  `happenstance-core`'s `Query` bounds tags per item, and 128 is this store's own
  `MAX_TAGS_PER_EVENT` — and both arrived as `AppendError::Store` wrapping
  SQLite's *"too many SQL variables"*. On the append path that is inside
  `BEGIN IMMEDIATE`, with the write lock held and the caller's decision already
  taken, which is the timing VT-24 rejects by name; VT-23's `Rejects:` line names
  the implementation itself, *"an adapter that generates one SQL parameter per
  item and silently fails past a driver limit"*.

  Both sites now partition on both of SQLite's pushdown limits, at the one entry
  point the module already had. Nothing is refused that was served before: a
  wider query becomes more statements, merged exactly as the arm partition's
  already are. `crates/happenstance-sqlite/tests/wide_tags.rs` is the standing
  guard — the conformance suite cannot reach either wall, because its floor is
  128 items at one tag each — and it asserts the partition one parameter under
  the budget, exactly at it, and one over.

## [0.2.0-alpha.1] — 2026-08-16

**The first published release, and it is a pre-release on purpose.** The API is
expected to move until the stable `0.2.0`; only one alpha resolves at a time,
and each is yanked when the next lands. `happenstance-testkit` publishes on its
own number, `0.2.0-alpha.1`, which moves *down* from its in-tree `0.2.0`: CF-32
gives it an independent number, not an independent maturity, and a stable suite
over a moving port is the promise this release refuses to make.

Everything under `### Added`, `### Changed` and `### Fixed` below was written as
it landed, phase by phase, rather than reconstructed from `git log` at release
time.

### Added

- **`happenstance-testkit` ships two stores that misbehave on purpose, because
  every store a consumer could reach behaves perfectly.** `FaultyStore<S>` and
  its `Send` sibling `SendFaultyStore<S>` wrap any event store and can be armed
  — `violate_next(n)`, `fail_next_read(n)` — to refuse an append with
  `ConditionViolated` naming **no** conflicting event, or to fail a read at its
  first polled item. The defect that detects: a retry loop that branches on
  `ConditionViolated::conflicting_position` being `Some`. It works against every
  in-process store and never retries against one reached over one-shot HTTP,
  which reports `None` conformantly — so until now the input that separates a
  correct caller from an incorrect one did not exist in-process at all.
  `GappyMemoryStore::with_stride(NonZeroU64)` is the second: a fully conformant
  store whose positions advance by a caller-chosen stride. The defect that
  detects: a read-model handler that computes its next position by adding one.
  Both stores run the full conformance suite themselves — the wrapper *unarmed*,
  so a disarmed fixture is proved not to be lying about ordering, positions or
  identity, and the gapped store with its stride, so its gaps are proved to be
  the freedom VT-11 grants rather than a defect. No conformance rule is added,
  so no adapter's CI can turn red because of this. Four items, all at the crate
  root: `FaultyStore`, `SendFaultyStore`, `FaultyStoreError<E>` — the projected
  error the port's associated type forces, because `MemoryStoreError` is
  uninhabited and there is no `S::Error` to fabricate — and `GappyMemoryStore`.
- **`happenstance-testkit` declares a `memory` feature, and it is on by
  default.** It gates `GappyMemoryStore` and forwards to a `happenstance-core`
  feature this crate already enabled unconditionally, so it adds no dependency
  and changes no resolution. What it buys is a switch `--no-default-features`
  can turn off, which is what keeps the feature powerset honest about a `#[cfg]`
  over a `pub` item.
- **`projection_store_conformance!` — a fourth rule family, and the first line
  an adapter author can write against `ProjectionStore`.** One line in your own
  `tests/` expands to one test per projection rule, named after the rule, on any
  of three runtimes: `__emit_projection_tokio` (the default),
  `__emit_projection_blocking` (no async runtime at all) and
  `__emit_projection_wasm`, which routes a skipped rule's stated reason to
  `console_log!` because `println!` writes nowhere on
  `wasm32-unknown-unknown`. The set is written in
  `for_each_projection_store_rule!` and nowhere else, and
  `no_orphan_projection_rules` fails by name if a rule is declared without being
  registered. It takes a `ProjectionFixture` — a new trait beside `Fixture`,
  whose `Store` is bound on `ProjectionProbe` rather than on `ProjectionStore`,
  so an adapter that cannot be observed cannot invoke the suite.
  `fixtures::MemoryProjectionFixture` and `fixtures::MemoryProjectionHandle` are
  the reference implementation to read first. `happenstance-testkit` now enables
  `happenstance-core`'s `conformance` feature unconditionally; that adds no
  dependency and no feature of its own.
- **A declined projection capability is a reported skip, never a silent
  absence.** `ProjectionFixture` gains three `Capability` constants —
  `SECOND_HANDLE`, which is a **MUST**; `RESET_REFUSAL`, which a store with
  no protection policy declines honestly; and `COMMIT_FAULT`, which says
  whether the store can be made to fail a `commit` — in the vocabulary the event-store
  family already uses, with no projection-local skip type and no second line
  shape. The defect this machinery detects is the one CF-18 names by hand: a
  capability-gated rule `#[cfg]`-ed out of the expansion, so that an adapter
  author who declares a capability unsupported to turn a red build green gets a
  green build and **no record of the trade** — a rule absent from the binary
  being indistinguishable, in CI output, from a rule that passed. The check is
  `mutation_coverage::projection_capability_skips_are_reported`, which drives
  the whole projection enumeration against a fixture that declines everything
  and asserts on `RuleOutcome` values rather than on stdout, because libtest
  exposes nothing programmatically. Declining `SECOND_HANDLE` **fails** rather
  than skips, carrying the fixture's own stated reason: a projection store whose
  commit is visible only to the connection that made it cannot be observed to
  keep PS-1 at all, so treating that as a recordable trade would certify an
  adapter nothing ever looked at twice.
- **`commit_advances_the_checkpoint`** — the first of the projection family's
  rules, and the baseline the rest of §4.11 is differential against. It detects
  a `commit` that returns `Ok` and makes **neither** the read-model row nor the
  checkpoint durable — an adapter that reports success and advances nothing, so
  a runner re-reads the same events forever and the read model never moves.
  That defect is not a straw man: PS-1's MUST is a *coupling* rather than a
  progress obligation, so "neither durable" satisfies the clause through its "or
  not at all" arm and passes the atomicity rule below. This is the rule that
  fails it. The checkpoint is read back through a **fresh handle**, which also
  catches a store whose commit is visible only to the connection that made it,
  and it is compared against the position the commit was given rather than
  against any literal, because the specification permits gaps.
- **`commit_is_atomic_with_the_read_model`** — PS-1 itself, and the invariant
  the projection port exists for. It writes a probe row into a batch, commits at
  a position, then reads the row **and** the checkpoint back through fresh
  handles and requires both present or both absent, never one. The defect it
  detects is a store that advances the checkpoint and silently drops the
  read-model write — the natural shape for any adapter whose read model lives
  somewhere other than its checkpoint table, and one whose consequence is a
  projection that skips every event the discarded batch would have applied, with
  no error anywhere and nothing in the log to find afterwards. It asserts the
  coupling and deliberately nothing else, so a failure here means one half
  landed without the other rather than something the baseline rule already owns.
  Its wrong implementation, `CheckpointOnlyStore`, is registered in the
  projection mutant registry and fails this rule by name, so the rejection is
  demonstrated rather than documented.
- **`failed_commit_leaves_both_unchanged`** — PS-1's *second* conjunct, the arm
  about a commit that reported failure, and the first projection rule gated on a
  capability. The defect it detects is a partial apply: an adapter that writes
  its read-model rows one statement at a time and writes the checkpoint last,
  with no transaction around the pair, so a failure on the checkpoint write
  leaves the rows durable while `commit` reports the error honestly. The caller
  is told the batch was refused; part of it has silently been applied, and the
  checkpoint that would have recorded it is not there. Every other rule in the
  family only ever sees a commit *succeed*, so a store can keep the first
  conjunct perfectly and still leak half of every failed batch. Reaching the
  failure needs the store's co-operation — nothing a caller holds can make a
  conformant `commit` fail — so the rule is gated on the new
  `ProjectionFixture::COMMIT_FAULT` and reports a skip carrying the fixture's own
  reason where the store has no fault to arm. `MemoryProjectionFixture` is such a
  store and declines, so the reference run prints a `SKIP` line for this rule;
  `PartialCommitStore` is the registered wrong implementation that fails the rule
  by name. (It is not the only one — `refused_reset_changes_nothing` below is
  declined too. `assert_reference_projection_declensions` pins the whole set by
  equality rather than any count written in prose.)
- **A projection mutant registry, and nine wrong stores in it.** The projection
  suite can now be shown to *fail* something, which is a different claim from
  passing against the oracle and is the only one worth anything to an adapter
  author. `tests/projection_mutation_coverage.rs` carries a hand-written
  `REGISTRY` of stores and the exact rules each fails, four meta-tests over it —
  every rule has a mutant, the registry and the store enumeration agree, each
  mutant fails **exactly** what it declares, and every row states the adapter
  shape that makes it plausible — and a `Defect` seam in which each hostile store
  overrides one step of a correct core. No pass rate is quoted anywhere over the
  set: the denominator is an author's choice, so a fraction reports how
  representative the author was while reading as though it reported how good the
  suite is. CF-5's conformant variant is named as an open hole rather than
  asserted over an empty set.
- **`rollback_leaves_both_unchanged`** — PS-8, and the reason `rollback` stays on
  the port even though a buffered batch could just be dropped: Rust has no
  `async Drop`, so an adapter holding a real transaction has no way to issue
  `ROLLBACK` and await it from a destructor. The defect it detects is an adapter
  whose `rollback` clears its own statement buffer, drops the guard and hands the
  connection back **without ever sending `ROLLBACK`** — every driver with
  implicit transaction handling makes that available, `Ok` comes back, and the
  rows the batch carried are still there afterwards. A test asserting only that
  `rollback` returned `Ok` certifies it. The rule reads both halves back through
  a *fresh* handle and compares the checkpoint against what it was before the
  rollback rather than against a position, so it asserts preservation and makes
  no claim about progress.
- **`dropped_batch_leaves_store_usable`** — PS-7, and the half of it that is
  actually the rule. "A dropped batch rolls back" alone certifies a store that
  has permanently lost its only writer, so this rule drops a batch **bare** — no
  `commit`, no `rollback` — and then opens and commits a *second* batch on the
  same handle and requires that second row to read back. The defect is an adapter
  whose `begin` checks a connection out of a pool and whose `Drop` returns it to
  nothing: `commit` and `rollback` both give it back, so only the path nobody
  writes a test for leaks, and the store answers `Busy` for ever after. A
  reviewer's probe found exactly that store, which is why the clause has a second
  half at all.
- **`commit_rejects_a_foreign_batch`** — PS-15. A batch begun on one store
  instance and committed on another must be refused as
  `CommitError::ForeignBatch`, and **neither store may move**. The defect is an
  adapter that stamps the batch per *type* rather than per instance — a `const`,
  a `Default`, a hash of the connection string — which is indistinguishable from
  correct in any test holding one store and lets a runner with two stores commit
  one projection's rows into the other's database. The check is at run time
  because the type-level fix was compiled and refuted: a lifetime names a region
  rather than an instance. This is the one rule in the family that does **not**
  want a second handle onto one store; it wants two isolated stores, which two
  `open()` calls already produce.
- **`commit_accepts_a_position_the_batch_did_not_write`** — PS-21, and the clause
  that makes a checkpoint a high-water mark of *consideration* rather than of
  application. The defect is an adapter that validates `position` against what
  the batch wrote, and registering it matters precisely because the misreading is
  **reasonable**: "advances `id`'s checkpoint to `position`" reads like a claim
  about applied work, and without this rule a validating store would be exactly
  as conformant as one that accepts. Two backends could disagree and both pass,
  which is a silent interoperability difference rather than a capability gap.
  What it costs in the field is a narrow projection — forty matches in
  thirty-seven thousand events — re-scanning the same range for ever on every
  restart.
- **`commit_rejects_a_regressing_position`** — PS-22. A commit naming a position
  strictly below the current checkpoint is refused as
  `CheckpointRegression { current, attempted }`, carrying both values so a caller
  can log the gap rather than re-derive it, and neither half moves. The defect is
  `UPDATE checkpoint SET position = ?` issued unconditionally, which is what
  everyone writes and which is correct until two runners share an id: under a
  redeploy where an old pod has not yet exited, the stale runner drags the
  checkpoint backwards and every event between the two positions is applied
  twice. The rule deliberately asserts nothing about an **equal** position,
  because the clause permits accepting one.
- **`distinct_projections_advance_independently`** — PS-23. Two projections in
  one store advance at their own rates, and neither one's commit may disturb the
  other's checkpoint or its rows. The defect is a checkpoint table with one row,
  one position column and no key — what a store that has only ever run one
  projection will write. The fastest projection drags every other one's
  checkpoint forward, and the slower ones skip every event between the two
  positions permanently, with nothing reported. It passes every other rule in the
  family, which is why this one has to exist separately.
- **`reset_clears_rows_and_checkpoint_together`** — PS-16, and the rule that
  makes `reset` one unit of work rather than two statements that usually both
  run. The defect it detects is the runbook procedure: clear the read model on
  one connection, update the checkpoint on another. That is what Norvant's night
  desk executed at 02:46:31, and the pod died at 02:46:33 before the second
  statement — so the runner restarted, read the *old* checkpoint, resumed past
  it, applied sixty-one events into an empty table and reported healthy. Both
  halves are read back through a **fresh handle** and asserted together, because
  the pairing is the claim and neither half alone is one. The rule also carries
  PS-16's failure-injecting arm without needing a fixture that can arm a fault:
  a batch begun on a different store instance is refused as
  `ResetError::ForeignBatch`, and a `reset` that errored must leave both halves
  exactly as they were.
- **`reset_is_scoped_to_one_projection`** — PS-17. The defect it detects is a
  `reset` that truncates the checkpoint table — one statement, no `WHERE`,
  obviously correct until a second projection shares the file. Kestrel Cold
  Chain's does: `van_stock` is rebuilt several times a day across 138 devices,
  and `fgas_ledger` is a hash chain a regulator already holds and must never be
  rebuilt at all. The rule commits rows and a checkpoint under **two** ids in one
  store and asserts the sibling's rows and checkpoint are untouched, which is
  what makes it non-decorative: without the sibling the same code passes and the
  ledger is destroyed in the field. It hands `reset` an **empty** batch on
  purpose, so that every row that disappears is the store's own doing rather than
  the caller's `probe_delete_all`.
- **`refused_reset_changes_nothing`** — PS-18, and the family's second
  capability-gated rule. An adapter must be able to refuse a reset for a
  projection its domain protects, and the operative half is that a refusal
  **changes nothing**: the defects it detects are a policy enforced anywhere
  except inside `reset`, so the call returns `Ok` and does the work, and a policy
  checked *after* the deletes have gone out, so the refusal is reported perfectly
  honestly over a read model that is already gone. A rule stopping at
  `matches!(err, ResetError::Refused)` certifies the second. Reaching a refusal
  needs the store's own policy, so the rule is gated on
  `ProjectionFixture::RESET_REFUSAL` and names the projection to protect through
  the new `ProjectionFixture::protect_from_reset`; `MemoryProjectionStore` holds
  no protection policy and declines, so the reference run prints a second `SKIP`
  line carrying that store's own words.
- **`fresh_projection_has_no_checkpoint`** — PS-38's second sentence, and the
  defect it detects is a checkpoint that answers for a projection nobody has ever
  built. A `checkpoint` resolving a missing row with
  `.unwrap_or(Checkpoint::Live { through: FIRST })` — what an author writes when
  the position column is `NOT NULL DEFAULT 1` — tells a runner that a read model
  that does not exist is authoritative and already considered through the first
  position. The runner then resumes *past* the events it has never applied, and
  every event at that position is skipped on the first run of every projection the
  store has never seen. The rule asks for one id no commit has named and requires
  the `Checkpoint::NeverRun` **variant**; it compares against no position, because
  the position it would compare against is the exact value the defective store
  writes.

  **It arrived a day late, and the delay is the interesting part.** §4.11 filed
  the rule under PS-19, whose `MUST` is scoped *after a successful `reset`* and
  therefore says nothing about an id never seen — so the first version of this
  rule convicted adapters of an obligation no sentence in the specification
  stated, and `PresumedLiveCheckpointStore`, the store registered to fail it, was
  **conformant**. The rule and its store were withdrawn rather than argued around.
  What brought them back is a clause and not a re-reading: ADR-0030 minted PS-38,
  whose second sentence is *"a `ProjectionId` no successful `commit` has named
  MUST read as `Checkpoint::NeverRun`"*, and the rule now cites that. No
  `[FROZEN]` clause was edited to make this pass; PS-19 is byte-identical across
  the whole episode. If you are writing an adapter, the practical consequence is
  that this obligation is `[PROVISIONAL]` — PS-38 falls to a store that answers
  `checkpoint` from a replica that may lag its own `commit`, and the clause names
  that falsifier itself.
- **`reset_is_not_commit_at_first`** — PS-19 and PS-20, and the rule that turns
  RUNBOOK's observation into an enforced rejection. The defect it detects is
  `commit(empty_batch, id, SequencePosition::FIRST, Live)` used as a substitute
  for a reset — **six deployment scenarios out of six reached for it and all six
  got it wrong**. It compiles, it returns `Ok` and the checkpoint moves, so
  everything anybody checks afterwards looks right; what it costs is event 1,
  permanently and silently, because a runner resumes strictly after the position
  it reads. The rule performs both operations on two ids in one store, asserts
  the checkpoints differ **by variant**, and then derives a resume point from
  each under the port's own rule — strictly after a recorded position, inclusive
  from the store's first position when the checkpoint is `NeverRun` — asserting
  the event at the first position is applied in the reset case and not in the
  substitute's. No runner is built: the derivation is four lines the rule owns.
- **`batch_reads_reflect_pending_writes`** — PS-12, and the first projection rule
  whose gate is not on the fixture. The defect it detects is a batch `get`
  implemented as one round trip on the connection the batch is already holding,
  so it answers from **committed** state: a projection doing `get` then `set`
  inside one batch reads the value from before the batch began, and every
  increment after the first is lost with no error anywhere — least visibly when
  the chunk is largest. The rule asserts the *value* it wrote, not merely that
  something came back, so a store answering `Some(0)` for everything fails it.
  An adapter whose batch offers no read path at all declares
  `ProjectionProbe::READS_THROUGH_BATCH = false`, which PS-12 permits outright,
  and gets a reported skip naming that constant — the switch is on the probe
  beside the store, because whether a batch can be read through is a property of
  the batch type rather than of the fixture's environment.
- **`rebuild_is_chunk_size_invariant`** — PS-13 and PS-14, both `[FROZEN]`. A
  rebuild runs at whatever chunk size fits the operator's memory budget, and this
  rule is what stops that becoming a correctness variable nobody logs. It replays
  one fixed sequence — `a, a, b, a, b, a` — at chunk sizes 1, 3 and whole-log
  against three isolated stores, each step a read-modify-write **through the open
  batch**, and requires the three runs' read models to be identical per key. The
  defects it detects are a batch that reads from committed state (which loses
  every repeat inside a chunk) and a batch that stages writes with
  `entry().or_insert(…)`, keeping the **first** value for a key — the natural
  spelling when a batch is thought of as a dedup buffer, whose reads are honest
  and which therefore fails only here. The increment is load-bearing: a plain
  `set` is chunk-insensitive by construction and would certify both clauses on
  nothing.
- **`rebuilding_is_distinguishable_from_live`** — PS-24. A reader deciding
  whether the rows in front of it are authoritative gets its answer from the
  checkpoint's variant, and the defect this detects is a rebuild in place behind
  a single position field: `Authority` arrives at `commit` and is dropped, so the
  checkpoint says `Live` over a half-built read model and every reader that asked
  is told yes. The rule commits two chunks claiming `Authority::Rebuilding` and
  one claiming `Authority::Live`, asserting the **variant** after each and never
  the position it carries. It builds no runner: everything it needs is on the
  port's own signature. It asserts nothing immediately after the reset that opens
  it, because a rebuild that has committed nothing correctly reads `NeverRun`.
- **A conformant projection variant, so both arms of a gate have a fixture.**
  `NoBatchReadStore` declares `READS_THROUGH_BATCH = false` and leaves
  `probe_read_through` `unimplemented!()` — the buffering and write-behind shape,
  whose batch has nothing to read from until it is sent — and is registered as
  `Kind::ConformantVariant` with an empty `fails` list. It is the projection
  registry's first conformant variant, so
  `projection_conformant_variants_pass_everything` lands with it: the only
  assertion in that binary that can point at a **rule** rather than at a store,
  because a rule over-specified beyond its clause fails a store that is
  deliberately, legally different. `NO_BATCH_READ_PATH` and
  `NO_BATCH_READ_PATH_REASON` are exported beside `NO_STORE_LIMITS` and
  `NO_CEILING_REASON` and are the second and last instance of the
  testkit-written-reason exception.
- **Five more wrong projection stores, and three declarations grown.**
  `TwoStatementResetStore` (the 02:46:31 truncate whose second statement never
  ran), `TruncatingResetStore` (`DELETE FROM projection_checkpoints`, no
  `WHERE`), `CommitAtFirstResetStore` (the substitute six scenarios reached for),
  and `RefusalAsSuccessStore` and `RefusalAfterTheFactStore` (the two halves of a
  protection policy that is not in the write path) are registered in the
  projection mutant registry, each failing exactly what it declares at a pinned
  assertion. Three existing rows grew rather than the new rules being weakened to
  preserve them, which is the exactness meta-test working: a store that makes
  nothing durable, one that stamps its batches per type, and one that validates a
  commit's position are each visible to a reset rule as well. Still no pass rate
  anywhere over the set. A sixth store — `PresumedLiveCheckpointStore`, a missing
  checkpoint row read as `Live` — is **held** with the rule it fails, for the
  reason stated above: it is conformant with PS-19 as the clause is written
  today.
- **`MemoryProjectionStore`, behind the existing `memory` feature** — the
  projection port's answer to `MemoryEventStore`, and the first implementation of
  that port anywhere that actually runs. It is the oracle a failing adapter is
  measured against, the target of a runnable `begin` → write → `commit` →
  read-back walkthrough on its own page, and the fix for the port's cold start:
  an adapter author now has something to copy. Costs no new dependency, and
  `MemoryProjectionBatch` and `MemoryProjectionStoreError` are exported beside it.
  With `conformance` also on, it implements `ProjectionProbe` and declares
  `READS_THROUGH_BATCH = true` — the apply-on-write end of the batch-shape axis
  the projection suite has to span.
- **`ProjectionProbe`, behind a new off-by-default `conformance` feature** on
  `happenstance-core` — the write seam the projection conformance suite drives an
  adapter's read model through. It lives beside the port rather than in
  `happenstance-testkit` because an adapter's own `tests/` directory is a third
  crate, where the orphan rule rejects the impl; here it costs an adapter author
  one feature flag on a dependency they already have and **no new edge in their
  dependency graph**. The feature is `[]`: no dependency, and it implies neither
  `std` nor `memory`.
- **Six adapter skeletons, as instruments rather than as adapters.**
  `happenstance-cloudflare`, `happenstance-postgres` and `happenstance-neon` are
  new; `happenstance-sqlite`, `happenstance-ladybug` and `happenstance-sync` grew
  real associated types. Every body is `todo!()` and every crate is
  `publish = false`, so nothing here changes what a consumer sees — but the ports
  have now been disagreed with by five storage shapes instead of one, and
  [`references/adapter-shapes.md`](references/adapter-shapes.md) records what each one said.
- [ADR-0009](.kb/decisions/0009-error-send-sync.md), settling ES-6 — the highest
  blast-radius open question in the workspace, and the last one that was
  semver-visible. **`Error` keeps its bound**; the stronger property becomes a
  marker trait that generic code opts into, and which turns out not to need the
  contract crate at all.
- Two mandatory gate steps building `happenstance-cloudflare` and
  `happenstance-neon` for `wasm32-unknown-unknown`. Both crates asserted that
  target in their own documentation and nothing checked it.

- **The conformance suite no longer requires `tokio`.** The rule set is
  enumerated in exactly one place, `for_each_event_store_rule!`, and the per-test
  wrapper is a parameter rather than something the testkit chooses. Three
  emitters ship — `__emit_tokio` (still the default, so existing callers are
  unaffected), `__emit_blocking` and `__emit_wasm` — and a runtime none of them
  covers needs no release of `happenstance-testkit`: write a `macro_rules!` that
  takes a list of identifiers and hand it to the registry yourself.
- `happenstance_testkit::block_on`, a twenty-line single-threaded executor with
  no `Send` bound and no dependencies. It is what makes the runtime-free harness
  runtime-free.
- A `no_orphan_rules` meta-test. A rule added to the suite without being
  registered used to produce no signal of any kind — it compiled, `cargo test`
  reported green, and an adapter was certified against twenty-six rules while
  its author believed it was twenty-seven.
- **The workspace's first `!Send` implementer of either port.**
  `LocalMemoryEventStore` — `Rc<RefCell<Vec<SequencedEvent>>>`, implementing the
  bare `EventStore` and nothing else — passes every rule under four harnesses,
  including `wasm-bindgen-test` on `wasm32-unknown-unknown` in CI.
  Until now the entire evidence base for the two-flavour port design was a
  `cargo check`: a compile of the trait, with nothing implementing the flavour
  that design exists for.
- A `wasm-conformance` CI job that **runs** the suite on
  `wasm32-unknown-unknown`, and a gate step that type-checks the harnesses for
  that target on every run. The two are different claims: `#[tokio::test]`
  type-checks for wasm32 and then cannot run there.
- [ADR-0008](.kb/decisions/0008-one-derivation-for-both-ports.md), which puts
  `ProjectionStore` under the same derivation scheme as `EventStore` — it had
  carried the identical construction since it was written and appeared in no ADR
  at all — and states what a provided body owes both flavours.
- A CONTRIBUTING section on adding a method to a port. The specification already
  claimed this was documented there; it was not.
- `cargo xtask reserve <name>`, which generates the `0.0.0` placeholder used to
  claim a crates.io name. Names are claimed one per phase, as the crate that
  justifies each becomes real.
- `happenstance`, `happenstance-core` and `happenstance-testkit` reserved on
  crates.io at `0.0.0`. Placeholders with no functionality; the first functional
  release will be `0.1.0-alpha.1`.
- A CI job running the full test suite at the 1.85 MSRV, dev-dependencies
  included. The existing job used `--no-dev-deps`, which is exactly the flag that
  hid `proptest` and `tokio` — both of which declare `rust-version = "1.85"` with
  no headroom, so the claim had never been checked.
- A gate step building the contract crate's documentation with
  `--no-default-features`.
- An inbound-equals-outbound licensing statement in `CONTRIBUTING.md`.
- `cargo xtask spec-trace`, which checks the architectural specification against
  the conformance suite and the case catalogue — maturity markers, falsifiers,
  rule names, case numbers and `file:line` citations — and **generates** §7.1 and
  §7.2 of the specification, failing the gate when the committed copy and the
  computed one disagree.
- A gate step asserting that each publishable crate's packaged artifact really
  contains `LICENSE-MIT`, `LICENSE-APACHE` and `README.md`. It parses the file
  list rather than trusting the exit status, and derives the set of publishable
  crates from `cargo metadata`, so promoting a stub is caught rather than
  remembered.
- Gate steps for the wasm32 feature powerset and, on nightly, the `docsrs`
  documentation configuration. The latter is the only thing that compiles
  `#![cfg_attr(docsrs, feature(doc_cfg))]` before docs.rs does — that is to say,
  before publication, which is the last moment it can be fixed.
- A weekly `cargo deny check advisories` job. A new advisory against an unchanged
  dependency is the one failure that arrives with no commit to trigger CI.

- **A fixture contract, replacing the bare `Fn() -> S` factory.** A conformance
  rule is now handed *how to make a fixture*, and a `Fixture` is a trait: one
  instance is one isolated backing store, each `connect()` is one handle onto
  that store, and two instances share nothing. That distinction is what the old
  signature could not express — it documented "a fresh, empty store" while
  accepting `|| store.clone()`, so no rule could call it twice without knowing
  which of the two it had been given, which foreclosed durability, reopen and
  every genuinely multi-connection check at once.
- **Capabilities, declared as associated `const`s.** `SECOND_HANDLE` and
  `REOPEN`, each either `Capability::SUPPORTED` or
  `Capability::declined("<reason>")`. A rule requiring a capability the fixture
  declines is still emitted as a test; it returns `RuleOutcome::Skipped` and the
  harness prints the stated reason. `#[cfg]`-ing it out instead would make a
  skipped rule indistinguishable in CI output from one that passed. The empty
  reason is unrepresentable: `declined` is a `const fn` that asserts.
- **The founding rules, named at last — each with the defect it detects.** The
  suite's first twenty-seven rules were only ever *counted* here. Nothing has
  been released, so every one of them ships in `0.1.0` and CF-29 obliges each to
  arrive with a changelog entry naming what it catches; the gate lint added this
  phase is what noticed that seventeen of them had none. The defects are the ones
  the mutant registry names, which is the only source for them that has been
  compiled.

  - **`append_is_atomic`** — probe-then-insert with no transaction around the
    pair: autocommit, a `SELECT` that answers the append condition, and rows
    already durable by the time the answer comes back, so `Err` is the only thing
    left to return. It is the only rule in the suite that rejects that shape
    through the *condition* path (ES-18), and a reviewer measured it passing
    every other rule as the suite then stood.
  - **`append_rejects_empty_batch`** — an insert of zero rows is a successful
    no-op in every driver, so refusing it is a decision the adapter has to
    *make*. One that passes the caller's slice straight through returns a
    position nothing was written at, which the caller then checkpoints.
  - **`append_returns_last_written_position`** — a position answered from a
    per-session cache rather than from the row just written. Strengthened where
    the fixture can open a second handle: the same claim read back through a
    connection that did not make the write, which is where a cache and a store
    stop agreeing.
  - **`condition_after_ignores_events_at_the_boundary`** — the textbook
    off-by-one. `after` is exclusive and `from` is inclusive, and one comparison
    serves both in the first draft, so every command whose caller read exactly to
    its own last event is rejected as contention it did not have.
  - **`condition_after_ignores_non_matching_events`** — `SELECT EXISTS(SELECT 1
    FROM events WHERE position > ?)`, the fast path someone adds when the tag
    join is the expensive half. It answers "has anything happened since" instead
    of "has anything I care about happened since", so a busy log refuses every
    conditional append in it.
  - **`condition_after_rejects_events_beyond_the_boundary`** — a position anchor
    spent as a row count. `OFFSET` is the parameter already in the paging query
    and a `u64` position slots into it without complaint; here spending it wrongly
    *admits* a write a concurrent command has already invalidated.
  - **`condition_rejection_is_reported_as_condition_violated`** — the DCB
    uniqueness shape implemented as a partial unique index, with the driver's
    `23505 unique_violation` passed straight through. Callers distinguish *retry*
    from *something broke* on this alone, and a store error is not retryable.
  - **`condition_without_after_allows_non_match`** — interning event types to
    avoid a string per row, where an unknown type yields an empty id list,
    `type_id IN ()` is a syntax error, and the clause is dropped rather than the
    query refused. The probe widens instead of narrowing and refuses a command
    nothing conflicts with.
  - **`condition_without_after_rejects_any_match`** — `condition.after.unwrap_or(FIRST)`,
    the `Option` collapsed at the boundary because the SQL wanted a value. A
    condition with no anchor stops meaning "nothing may match" and starts meaning
    "nothing after the first event may match", which is precisely the shape that
    lets a duplicate through.
  - **`positions_are_unique`** — `INSERT … VALUES (?1, …), (?1, …)`, which is
    correct while `?1` is `nextval()` and wrong the moment the position is
    precomputed in Rust and bound once for the whole statement. Every
    single-event append in the suite assigns one position and cannot see it; a
    two-event batch gives two events the same position, and every consistency
    boundary anchored on one of them then covers the other.
  - **`query_item_combines_types_and_tags_with_and`** — the clause vector
    `join(" OR ")`ed at both levels. Harmless whenever an item carries a single
    constraint, which is why it survives every other rule in the suite; an item
    naming a type *and* a tag then matches events carrying either.
  - **`query_item_tags_are_and`** — `WHERE (k=? AND v=?) OR (k=? AND v=?)` with
    no `GROUP BY … HAVING COUNT(*) = n`. The per-tag predicate is right and only
    the aggregation is missing, so a two-tag item matches an event carrying
    either tag and the consistency boundary widens to every entity sharing one.
  - **`query_item_rejects_partial_tag_overlap`** — the same missing aggregation
    seen from the other side, and a separate rule because an over-wide match and
    a missing exclusion are different assertions: an event holding one of an
    item's two tags must *not* come back, and under an `OR` it does.
  - **`query_item_tags_match_supersets`** — tags serialised into one canonical
    column and compared with `=`, which is what an adapter does to avoid a side
    table and a join. Every exact-match rule still passes; an event carrying an
    *extra* tag quietly stops matching a query that selects it.
  - **`query_item_types_are_or`** — an item's type list read as a conjunction,
    which matches nothing at all, and any tag join written as an `INNER JOIN`,
    since a type-only item is exactly the query whose events may have no tag row
    to join to.
  - **`query_matching_nothing_yields_empty`** — a query naming a type no event
    carries. Under interning the id lookup returns nothing, the empty clause is
    dropped rather than the query refused, and "no matches" comes back as *every
    event in the store*.
  - **`read_from_is_inclusive`** — `from` handled as an index rather than a
    threshold, for the same reason as above: `OFFSET` is already in the paging
    query. A projection resuming from its checkpoint then skips the event it
    checkpointed at, once per restart, with no error anywhere.
  - **`read_backwards_from_with_limit`** — three defects meet here, which is why
    the combination is its own rule: a direction that is a `bool` in one struct
    and a hard-coded `ASC` in the string another struct builds, an anchor bound
    to `OFFSET`, and the `LIMIT n + 1` every cursor-paging implementation fetches
    to answer "is there more" and this one forgot to trim.
  - **`read_backwards_limit_applies_after_filtering`** — the mirror of
    `read_limit_applies_after_filtering`, and separate because the direction and
    the limit are applied by different code: a store that filters in the
    application after `LIMIT n` returns fewer than *n* matches, sometimes none,
    while a caller reading "no more events" stops.
- **Three conformance rules, 27 → 30.**
  `two_fixture_instances_observe_none_of_each_others_appends` (two fixtures share
  nothing), `two_handles_observe_each_others_appends` (an append through one
  handle is visible to a read *and* to a tagged append condition through a
  second — which rejects a cached `max(position)` fast path, a per-connection
  repeatable-read snapshot and an advisory lock scoped to one pool member, all
  three of which passed every earlier rule), and
  `acknowledged_writes_survive_a_reopen`, gated on `REOPEN`.
- **`happenstance_testkit::fixtures::MemoryFixture`**, the reference `Fixture`
  and the worked example to copy. It is also the workspace's first fixture to
  *decline* a capability with a stated reason, which is what makes the skip
  machinery non-vacuous.
- **The proptest generators are public**, in `fixtures::strategies`, behind an
  off-by-default `proptest` feature, alongside a re-export of the `proptest` they
  speak — exporting a generator without the trait it returns is only half an
  export. The testkit always claimed an adapter pushing query matching into SQL
  should be able to reuse them; they were private functions in an
  integration-test binary, reachable by nobody. Off by default also means the
  testkit's own property tests only run under `--all-features`, which is what
  `cargo xtask ci` passes; a bare `cargo test -p happenstance-testkit` now runs
  none of them and says so only by their absence.
- **Two wrong implementations in the testkit's own `tests/`**, because a rule no
  implementation can fail is decorative. `CachedHeadFixture` refreshes its
  `max(position)` cache on its own appends and nothing else, and fails
  `two_handles_observe_each_others_appends` on the append side while reading
  correctly; `DurableFixture` rebuilds its store from a durable log on `reopen`
  and is the first fixture in the workspace to *support* `REOPEN`, so
  `acknowledged_writes_survive_a_reopen` executes rather than reporting a skip
  everywhere — with a losing sibling that acknowledges before committing to
  prove it can fail.

- **Nine conformance rules for the value edges, each with the wrong
  implementation it rejects.** Everything the rest of the suite exercises sits in
  the *middle* of a range — `append_preserves_event_payload` builds one event
  with a thirteen-byte payload and eight bytes of metadata, which are exactly the
  two values that make a lossy column mapping look total. The new rules sit on
  the boundaries. **The four minima are `[PROVISIONAL]` and phase 4 freezes
  them**, so those rules assert the clause's numbers rather than a constant,
  which does not exist yet.

  - **`append_preserves_an_empty_payload`** — one row-mapping helper written as
    `(!blob.is_empty()).then_some(blob)` and bound to both blob columns, because
    `metadata` genuinely is optional and `data` is not. Against a `data BLOB NOT
    NULL` column that is a constraint violation on a perfectly legal event;
    against a nullable one it is silent loss.
  - **`metadata_distinguishes_absent_from_empty`** — the nullable half of the
    same helper. `metadata: None` means *the writer attached none* and
    `Some(&[])` means *the writer attached a zero-length blob* — a codec that
    emits nothing for an empty struct produces the second — and a driver mapping
    a zero-length value to `NULL` collapses the pair. A consumer branching on
    `metadata.is_some()` then reads two different writers identically.
  - **`store_accepts_a_max_length_identifier`** — `VARCHAR(64)` chosen by
    eyeballing a domain whose longest event type is thirty characters. MySQL in
    non-strict mode truncates rather than erroring, so the write succeeds and the
    read returns a name that is nearly right; the same column at the byte/character
    boundary loses a multi-byte identifier that fits by specification.
  - **`store_accepts_non_ascii_identifiers`** — a `latin1` column, or a
    `VARCHAR` where the driver wanted `NVARCHAR`. The transcode is silent and
    every codepoint outside the charset becomes `?`, which turns Persian,
    Devanagari and an emoji ZWJ sequence into the same identifier.
  - **`store_accepts_the_guaranteed_minimum_payload`** — an undocumented row-size
    ceiling met at write time. VT-21 obliges a store to carry 65,536 bytes of
    payload; a 4 KiB page limit or an inline-blob threshold refuses an event the
    contract says is legal, and the caller has no way to know where the line is.
  - **`store_accepts_the_guaranteed_minimum_tag_count`** — tags joined into one
    `VARCHAR(255)` column to avoid a side table. VT-22's sixty-four tags overflow
    it, the overflow is dropped unreported, and the events that vanish from a
    query are exactly the ones carrying the most tags.
  - **`store_evaluates_a_query_at_the_guaranteed_minimum_item_count`** — one
    bound parameter per query item, chunked to fit the driver's limit, and the
    chunks never unioned. VT-23's 128-item query returns the first chunk's
    matches; a decision model built from it is missing whole entities.
  - **`store_accepts_the_guaranteed_minimum_batch_size`** — a multi-row `INSERT`
    meeting its parameter ceiling. VT-24's 128-event batch is refused *after* the
    caller has taken its side effects, which is the one point in a command where
    a failure cannot be retried cleanly.

- **`append_is_atomic_under_a_mid_batch_fault`, and a third fixture capability to
  make it possible.** ES-18's two existing rules both reach the write path
  through the append *condition*, where a conformant store decides before it
  writes anything — so the case where two rows land and the third fails was never
  reachable. It still is not reachable from outside: a decorator sits above
  `append`, which is the unit the port makes atomic. So `Fixture` grows
  `MID_BATCH_FAULT` and `arm_mid_batch_fault(after)`, both **defaulted to
  declined**, which means existing fixtures need no change and a store with no
  fault to inject reports an honest skip rather than a silent pass.

- **Five gate steps for the four clauses that named one and did not have one**,
  plus the disposed-rule check §7.4 scheduled. Each is a file read, each states
  in its own documentation what it does *not* verify, and each was demonstrated
  to reject something before being trusted — which is how the array-literal half
  of CF-6's found its own off-by-one, having silently matched nothing on the run
  that reported the tree clean.

  - `lint-clock` (CF-33) rejects `std::time`, `Instant`, `elapsed` and `sleep`
    in `happenstance-testkit/src`. It matches code only — comments removed,
    string contents blanked — because `concurrency.rs` explains at length why
    the watchdog it does not have is forbidden, and a lint that fired on that
    sentence would be repaired by deleting it.
  - `lint-position-literals` (CF-6) rejects an integer-list literal outside
    index position, and a `SequencePosition` built from a literal, across all
    three files rules live in. `GappedPositionStore` remains the enforcement;
    this is the cheap second line and says so.
  - `lint-changelog` (CF-29) requires every rule in all three files rules live
    in to be named in this file, in an entry carrying at least 120 characters of
    prose per rule it names. **Its first run found twenty-five of fifty-five
    rules with no entry at all** — see the founding-rules entry above, which
    exists because of it. Three more surfaced when it stopped reading `suite.rs`
    alone and stopped matching rule names as bare substrings: a rule that is a
    *prefix* of a longer one was being discharged by the longer one's entry, so
    `append_is_atomic` and `positions_are_unique` were reported satisfied while
    carrying nothing of their own.
  - `lint-testkit-version` (CF-32) fails if the testkit's `[package]` version is
    absent or inherited from the workspace.
  - `lint-retired-rules` (§7.4) fails when a rule named by a clause's `Retires:`
    line is still defined in any of the three. `spec-trace`'s check 6 accepts
    `claimed || retired`, so a disposition satisfies it forever — the phase-3
    retirements sat in that state for a phase and all three were wrong. It also
    parses a fixture clause of its own on every run, because there is no
    `Retires:` field left in the document to exercise the parse against: without
    that, renaming the field would leave the check printing green for ever.

- **A mutant registry, and the suite's proof that it discriminates**
  ([ADR-0010](.kb/decisions/0010-the-suite-must-prove-itself.md)). Fifty-two stores
  in `crates/happenstance-testkit/tests/mutation_coverage/`: fifty wrong
  implementations, each naming the real adapter shape that makes it plausible,
  and two *conformant variants* that must pass everything. Each is declared as
  data — the exact set of rules it fails, why it fails them, and where — and
  eight meta-tests hold the declaration to what actually happens, in both
  directions.
  Every rule now has at least one implementation that fails it; before this,
  none had ever been shown to reject anything, and a reviewer had measured four
  plausible wrong stores passing the suite. This is the artefact that makes a
  decorative rule *unwriteable*: adding one fails
  `mutation_coverage::every_rule_has_a_mutant` until its wrong implementation is
  named. **Adding a conformance rule now costs a rule, a mutant and a changelog
  entry** (CF-29) — see CONTRIBUTING.

  A mutant is held to failing *for the reason it claims*, not merely to failing
  (CF-2). A declared assertion failure must have been raised in `suite.rs` — so a
  store that falls over, or a fixture whose modelled defect has been deleted,
  is rejected rather than counted; a declared store panic must **not** have been.
  And each `(mutant, rule)` pair may pin the exact assertion message it trips, so
  a mutant that starts failing the right rule at the wrong assertion goes red
  instead of quietly ceasing to demonstrate what its provenance claims.
- **Two conformant controls**, which are the half that catches
  over-specification. `GappedPositionStore` assigns positions in steps of seven
  starting at 4,096 — legal for any adapter allocating from a sequence with
  `CACHE 7`, from a transaction id, or with a shard id in the low bits — and
  `PagedStreamStore`'s read stream is never ready on first poll, which is what
  any store with a network under it looks like. A rule either of them fails is a
  rule asserting more than the specification permits, and nothing in the
  workspace could catch that before.
- **`nothing_below_an_observed_position_appears_later`, 30 → 31 rules** (ES-10,
  CF-13). Once any reader has observed an event at position *P*, no later read
  may yield an event at a position ≤ *P* that was not already visible. **The
  defect it detects is what Postgres does by default**: `nextval()` allocates
  outside the transaction, so a writer takes a low number, does its work, and
  publishes its row after a later-numbered writer has already committed — at
  which point a caller conditioning on `after: 100` never saw 99,
  `is_violated_by` reports no violation, and the consistency boundary stops
  enforcing with no error anywhere. The rule creates two `append` futures from
  one handle and drives them by hand, one poll at a time, in the order A, B, B,
  A; there is no thread, no executor, no `Send` bound and no clock, so it is
  deterministic on every target the suite runs on. `PreCommitPositionStore` in
  the testkit's own `tests/` is the registered mutant that fails it. An adapter
  that allocates its positions under a lock it holds until commit — every
  adapter in the workspace — passes it on the first poll and has nothing to do.
- `cargo xtask proof-artefact`, a mandatory gate step that asserts the
  meta-tests are present — out of `cargo test -- --list` — before running them.
  Naming the test target catches its deletion; `cargo test` exits 0 on `running
  0 tests`, so it does not catch its emptying.
- **`event_store_model_conformance!`, a second and additive rule family.**
  Behind the testkit's off-by-default `proptest` feature. Its single rule is
  `ops_agree_with_the_model`, and the defect it detects is the one no *named*
  rule can be written for: an adapter that is right about every sequence anybody
  thought to enumerate and wrong about a sequence nobody did — a `from` bound
  that is an offset only after a batch of two, a condition probe correct except
  when the anchor is the head. It takes the same
  fixture and drives your store through generated sequences of appends,
  conditional appends and reads, checking each against a model of the log and
  *predicting* every conditional append's outcome before calling. Positions are
  never generated: the generator emits a **symbolic anchor** — first, middle,
  head, one beyond the head — resolved at execution against what your store
  actually assigned, so the same test runs unchanged against a store whose
  positions are dense from 1 and one whose positions step by seven from 4,096.
  It replaces no rule. Measured against the proof artefact
  (`the_model_rule_rejects_exactly_what_it_claims`, the seventh meta-test), it
  rejects thirty of the fifty mutants and neither conformant variant; the
  twenty it misses are three shapes — nine unreachable (empty batch, second
  handle, second fixture instance, durability, and the three whose defect is a
  window between overlapping futures), one that does not exist until a *fixture*
  is armed, and ten outside the generators' value range, which is what the named
  value-edge rules are for.
- **`event_store_concurrency_conformance!`, a third and additive rule family —
  opt-in, and with no timeout in it anywhere.** Eight contenders on real OS
  threads against one backing store, checking five things a sequential rule
  structurally cannot — each, as CF-29 asks, with the defect it detects:

  - **`exactly_one_of_n_contenders_commits`** — exactly one winner of eight
    handlers that decided from one snapshot. The defect is a probe followed by
    an insert with a window between them: `SELECT 1 FROM events WHERE …` and
    then `INSERT`, with no `BEGIN` between and no `SERIALIZABLE` under, which is
    what an adapter writes when its driver's convenience API is one statement
    per call. It answers correctly and acts on an answer that has gone stale,
    and with one caller at a time nothing exists that could make it stale — so
    every sequential rule in the suite passes it.
  - **`k_disjoint_boundaries_admit_exactly_k_commits`** — four *disjoint*
    consistency boundaries admitting exactly four commits. The defect is a
    conflict check coarser than the condition: optimistic concurrency control on
    one global version number, `UPDATE … WHERE version = ?`, or a `SERIALIZABLE`
    adapter mapping `40001 serialization_failure` onto
    `AppendError::ConditionViolated`. A sequential writer never overlaps anybody
    and so never serialisation-fails; under contention it reports conflicts
    between commands that share no query at all, which is the steady state of a
    busy store with many independent entities.
  - **`positions_are_unique_under_concurrent_appends`** — positions unique under
    concurrent appends. The defect is a head read across a suspension: the
    in-process form of `SELECT max(position) FROM events` issued *before* the
    transaction that will use it, so two writers that read the counter together
    assign the same rows. The sequential form does not exist — with one writer
    the read and the write-back are adjacent and the counter is never stale.
  - **`append_returns_the_callers_own_last_position`** — `append` returning the
    caller's own last position rather than the store's head. The defect is
    `INSERT …;` followed by `SELECT max(position) FROM events` as two statements
    with no transaction around them, which is what an adapter writes when its
    driver cannot give it `RETURNING` on a multi-row insert. Sequentially the two
    values are the same number. The caller checkpoints a projection at the wrong
    one, or builds the next `AppendCondition::after` from it, and silently skips
    every event another writer landed in between.
  - **`a_concurrent_reader_never_sees_a_partial_batch`** — a reader that never
    sees a batch part-written. The defect is a row-at-a-time insert loop with no
    transaction around it: `for event in batch { conn.execute(INSERT, …)? }`
    with the `BEGIN` forgotten. Every row lands, so the store is correct at rest
    and every sequential rule passes it; a reader looking *while* the loop runs
    sees a command that half-happened and can build a decision model from it.

  Three things to know before invoking it. **It is opt-in**, and its bound is
  `F::Store: EventStore + Send` — a `!Send` adapter such as a Durable Object
  cannot run it and is not expected to; the module records why the *`Send`
  flavour* of the port turns out not to be needed, which was a surprise.
  **It replaces nothing**: `racing_conditional_appends_elect_one_winner` stays,
  because it fixes the semantics this family then tests under contention.
  **There is deliberately no watchdog** — CF-33 forbids a conformance rule from
  reading a clock, and liveness rests on your CI job timeout instead, so a store
  that deadlocks hangs rather than naming a rule.

  Non-vacuity is measured rather than claimed. Six thread-safe stores — one
  correct control and five that are each wrong in one way no sequential rule in
  the suite can see, from `SELECT max(position)` before `BEGIN` to a global
  version check that reports contention between commands sharing no query — are
  driven through all five rules with every verdict pinned, in both directions,
  by an eighth meta-test.
- **Two naive-oracle property tests**, `query_matches_agrees_with_a_naive_definition`
  and `is_violated_by_agrees_with_a_naive_definition`. These are what make the
  model above non-circular, and they had to be written first: `Query::matches`
  was constrained only algebraically — every one of those laws is satisfied by a
  function returning `true` — and `AppendCondition::is_violated_by` had no
  property at all.
- **`fixtures::strategies` gained `any_query_item`, `any_query` and `any_event`.**
  Public for CF-21's reason: an adapter pushing query matching down into SQL is
  asserting the same laws about its `WHERE` clause, and generators reachable by
  nobody made that claim false.

- **Fifteen conformance rules closing the measured gaps, 31 → 46** (CF-7 – CF-12,
  ES-9, ES-14, ES-15, ES-20, ES-25, ES-27, ES-28, ES-36), each with the
  wrong implementation it rejects. Fourteen new mutants land with them, 27 → 41
  registered subjects. The two that matter most to an adapter author:
  **`condition_with_an_unheld_tag_does_not_reject`** rejects a probe that drops
  the tag join and matches on type alone — the canonical DCB uniqueness shape,
  which rejects *every* command touching any entity of that type while passing
  every other rule, and which nothing could see before because every condition in
  the suite was built from types; and
  **`read_limit_applies_after_filtering`** with its backwards mirror rejects
  `SELECT … LIMIT n` with the query's predicate applied to the rows that come
  back, which a reviewer measured passing the suite as it stood.

  The rest, each with the defect it detects, because a bare rule name gives an
  adapter author whose CI has gone red no way to tell "my adapter has a defect"
  from "the suite changed" (CF-29):

  - **`condition_matches_on_tags`** — a condition probe that compares serialised
    tag sets with `=` instead of matching supersets, so a stored event carrying
    an *extra* tag stops violating a condition it does violate.
  - **`duplicate_items_do_not_duplicate_events`** — a tag side-table join without
    `DISTINCT`: an event carrying three tags comes back three times from
    `Query::all()`, the query every projection runner starts from.
  - **`untagged_events_match_query_all`** — the same join written as an `INNER
    JOIN`: an event with no tags has no row to join to and disappears entirely.
    Silent data loss.
  - **`query_item_order_does_not_change_the_result_set`** — one statement per
    query item, unioned client-side and never merge-sorted, so the result order
    is the item order rather than position order.
  - **`reading_an_empty_store_yields_nothing`** — a paging window anchored on
    `max(position)` decoded into a column type that cannot hold `NULL`. The
    adapter fails on a store whose only fault is being new.
  - **`read_from_composes_with_multi_item_query`** — `WHERE a OR b AND position
    >= ?` without parentheses. The cursor binds to the last item alone, so a
    resuming projection re-delivers already-checkpointed events forever with no
    error anywhere.
  - **`empty_batch_is_refused_before_the_condition_is_evaluated`** — an empty
    batch answered by the condition check, so `append(&[], Some(&c))` reports
    `ConditionViolated` — "retry" — for what is unambiguously the caller's own
    bug. This was the reference implementation's own defect; see *Fixed* below.
  - **`condition_against_an_empty_store_admits_the_append`** — an `EXISTS` probe
    whose SQL returns a `NULL` the code reads as true on an empty table, so every
    adapter's very first conditional append is rejected.
  - **`condition_after_beyond_head_admits_the_append`** — an adapter that
    validates an incoming `after` against its own head and errors on a position
    it has not assigned. Fatal to a peer resuming after a gap.
  - **`condition_after_beyond_the_last_matching_position_admits_the_append`** —
    a probe that ANDs two uncorrelated predicates, *does any event match* and *is
    the head above `after`*, which is what the check becomes when the existence
    test and the position test are written as separate subqueries. It rejects
    every command whose caller read past the last event touching its own entity:
    the steady state of a quiet entity in a busy store, reported as contention.
  - **`interleaved_appends_on_one_handle_elect_one_winner`** — an adapter that
    drops its borrow around an `.await` and leaves a window between its condition
    probe and its write, so two writers each see a store missing the other's row
    and both commit. For a `RefCell` store the same shape panics; for a pooled
    SQL adapter holding one connection it deadlocks.
  - **`a_live_read_stream_does_not_block_an_append`** — a read stream that keeps
    a borrow of the store alive while the caller holds it: rusqlite yielding rows
    from an open statement, an `Rc`-shared cursor, a pooled adapter that checks a
    connection out in `read` and returns it in `Drop`.
- **The re-entrancy pair is registered.** `BorrowHoldingStore` — a `read` stream
  that keeps a borrow of the store alive — and `AwaitAcrossBorrowStore` — an
  `append` that holds an exclusive one across an `.await` — were the two wrong
  stores CF-2 rejects the *shape* of: each was driven by a hand-written
  `#[should_panic]` recording only that something failed. They could not move
  into the registry until the rules they fail existed, and they moved in the same
  change as those rules. `tests/local_conformance.rs`'s `mutants` and
  `reentrancy` modules are gone. **One asymmetry is worth knowing before you
  write an adapter:** for a `RefCell` store this defect is a panic; for a pooled
  SQL adapter holding one connection it is a **deadlock**, and a hung conformance
  run names no rule at all.

- **Nine conformance rules for read options, the query algebra and read
  isolation, 55 → 64.** Phase 4 is the phase that could write them: three needed
  `ReadOptions::to`, which did not exist; one needed `limit` to be
  `Option<usize>`, because a zero was discarded by the builder before any adapter
  saw it; and two needed nothing but the observation that a rule can supply its
  own pause point by polling a stream once, which is what ADR-0011 corrected. Each
  ships with the wrong implementation it rejects, and
  [ADR-0011](.kb/decisions/0011-read-laziness-and-isolation.md) is the decision behind
  all nine.

  - **`read_to_is_inclusive`** — an adapter that accepts `ReadOptions` by value,
    matches on the fields it recognises and ignores the rest. It is the shape
    every `#[non_exhaustive]` options struct invites: the code compiles unchanged
    when a field is added, and a backfill worker given the closed window [1, *H*]
    reads to the end of the log instead. There is no error anywhere — the tail
    worker beside it simply processes the overlap a second time. The second
    implementation it rejects reads the bound as exclusive, which costs one event
    at every chunk boundary and is invisible until the chunks are reassembled.

  - **`read_from_and_to_bound_a_closed_window`** — the two bounds applied to
    different halves of the same statement. A store that honours the upper bound
    and treats the lower one as an `OFFSET` — the parameter already sitting in its
    paging query — slides the whole window down by the lower bound's numeric
    value, which is a different window entirely on any store whose positions do
    not start at one. The result is the right *number* of events and the wrong
    ones, which is the failure mode nobody notices in a smoke test.

  - **`read_to_under_backwards_bounds_the_older_end`** — `WHERE position <= ?`
    copied verbatim into the descending branch, so the upper bound never swaps
    ends. It is *correct* reading forwards, which is what makes it survivable:
    every forward rule passes and a backwards read comes back with the oldest
    events instead of the newest. This is its own rule rather than a third
    assertion elsewhere precisely because one registered adapter fails it and
    nothing else in the suite sees that adapter at all.

  - **`read_limit_zero_yields_nothing`** — a budget of zero read as no budget,
    which is the DCB reference implementation's `if (limit)` falsiness and,
    equivalently, `happenstance-core`'s own pre-phase-4 `NonZeroUsize::new(limit)`.
    The caller it breaks is the one who computed the zero: a paging loop writing
    `.limit(budget - fetched)` that reaches parity does not read nothing, it reads
    **the entire log, unbounded, silently**, and the memory ceiling it was
    protecting stops being a ceiling with no error and no failing test. The second
    implementation it rejects is the `LIMIT n + 1` cursor probe, which hands back
    one event when it was asked for none.

  - **`limit_applies_across_items_not_per_item`** — a store that cannot express a
    disjunction in one statement, emits one per query item, and writes the row
    budget onto each of them, because that is where the paging clause lives. The
    union is then merge-sorted perfectly well, so every ordering rule still
    passes, and a caller who asked for four events is handed a page it did not
    size — while its own paging arithmetic goes on being computed from the number
    it asked for.

  - **`read_from_a_gap_position`** — an anchor implemented as an equality seek or
    a `rowid` offset rather than as a range scan, which is plausible wherever
    positions came from a dense counter and the author assumed density. The
    specification permits gaps, so a projection resuming at a position nothing
    occupies must be given the next event past it; a seek returns empty and the
    projection stalls forever with no error anywhere. The rule anchors on the one
    unoccupied position every store has — the one above its head — and reads
    backwards from it, which is a case nothing in the suite reached before.

  - **`query_union_is_item_concatenation`** — a store that interns a query's items
    **by their type list**, so a second item carrying the same types is dropped
    and its tag constraint goes with it. `QueryItem::new` already sorts and
    deduplicates *types*, so extending the idea one level up looks like the same
    move; the query then selects a strictly smaller set than the caller asked for.
    No order-invariance rule can catch it — deduplicating the items is precisely
    what makes their order stop mattering — so only a match-set claim over an item
    whose presence changes the set rejects it.

  - **`read_result_is_stable_under_concurrent_append`** — a store with no cursor
    issuing an independent statement per page against whatever it holds *now*,
    which is the natural shape for a transport that answers one buffered document
    per round trip. The result grows under the caller's feet, and the damage is
    not the extra event: the caller derives its append condition's boundary from
    the maximum position the read observed, that maximum sits above an event the
    read never showed it, and the condition then instructs the store to ignore
    exactly what was missed. A torn read does not become a rejected append; it
    becomes an accepted one.

  - **`query_items_share_one_snapshot`** — the same tear one level finer: an
    adapter emitting one SQL statement per query item, so an event matching the
    first item that lands between two statements is silently absent while the
    observed maximum position sits above it. It needs no visibility hole and no
    sequence trick, only two statements, and it is the natural shape for a
    one-round-trip peer. The rule is portable because the pause point is the poll
    boundary the rule itself controls rather than a fixture that can be halted
    between round trips — which is the correction ADR-0011 makes to the
    specification's own account of why this was blocked.

- **Seven wrong implementations behind those rules**, in the testkit's mutation
  registry, because a rule no implementation can fail is decorative:
  `ToBoundIgnoredStore`, `ToIsExclusiveStore`, `BackwardsToIsAnUpperBoundStore`,
  `LimitZeroIsUnlimitedStore`, `LimitPerItemStore`, `ItemDedupByTypeStore` and
  `RefetchingPagedStore`. The last of those is the self-paginating adapter
  ES-11 has always named and nothing had compiled: it is the *recommended*
  pagination with the position ceiling missing, which is one line rather than a
  redesign, and is why phase 4 promotes that ceiling from advice in a
  justification paragraph to a MUST.

- **Nine conformance rules for the facts a store assigns rather than the caller.**
  `SequencedEvent` grew an `EventId` and a `RecordedAt` this phase, and a field
  nothing can be wrong about is a field no rule needs. These nine are what makes
  them checkable, together with seven new mutants in the testkit's own registry.
  Two of the nine are gated on `Capability::REOPEN` and report a skip against any
  fixture with no durable medium behind it.

  - `append_stamps_identity_and_time` catches the adapter that **makes an event's
    identity or time up at read time instead of persisting it at write time** — a
    row mapper that synthesises an `EventId` from the row's ordinal in the result
    set, or fills `recorded_at` from the connection's clock, because the column was
    never added. Such a store agrees with itself perfectly under any single query,
    which is why the rule reaches one event twice, once through `Query::all()` and
    once through a query that selects it alone, and compares the whole
    `SequencedEvent`. It is the defect that passes everything until the first
    reopen, and then loses an audit trail rather than an assertion.

- `append_stamps_a_local_event_id` catches two stores that disagree with the
    contract about where a locally appended event's identity comes from. One
    computes it from something other than the position it assigned — a content
    hash, or a `RETURNING` value read once per statement — so `id.position()` and
    `position` part company for an event that never left the store it was written
    to. The other mints a fresh `StoreId` for every **append** rather than for
    every open: it never reissues a pair, so it satisfies the letter of the
    incarnation rule, and it makes every event its own origin, which is what a
    peer's watermark and the replication sort both degenerate under.

- `event_ids_are_unique_within_a_store` catches the store that lets one
    `EventId` name two events, which the specification makes the store's
    obligation and not the caller's. The realistic shape is a multi-row `INSERT …
    RETURNING` whose returned identity is read once and bound to every row of the
    batch — the positions stay correct, so both position rules pass and nothing
    else in the suite notices, and the store is left holding two events it has no
    way to tell apart. An ingest path that deduplicates on that identity then drops
    a real fact with no error and no symptom.

- `appending_equal_events_yields_two_events` catches a **content-hash identity
    scheme, and any store that deduplicates on payload equality**. Appending two
    structurally equal events in one batch must produce two events, at two
    positions, with two identities; a store that derives identity from the bytes
    collapses them into one. The failure has no error path: a refrigeration
    engineer consuming two of the same part on one work order writes two
    byte-identical events, the second disappears, and the van's stock balance is
    permanently one unit high with nothing reporting it.

- `event_id_is_not_matchable_by_query` catches the **tag-materialised identity**:
    a store that writes an extra row into its tag side table so that membership can
    be answered out of the index it already has. The tempting part is that the tag
    is the adapter's rather than the caller's, so events still round-trip
    byte-for-byte and every payload-fidelity rule keeps passing. What it costs is
    structural — identity is a point lookup on a unique key and a query item is a
    set-superset predicate, so grafting one onto the other gives the item a third
    semantic and breaks the union identity the fan-out runner depends on.

- `reopened_store_does_not_reissue_an_event_id` catches **a store that keeps its
    incarnation across a reopen and restarts its position counter**, which is what
    a restored backup looks like from the inside: genuinely new events are minted
    with pairs the store has already issued to different ones, every peer's
    deduplication treats them as already-seen, and real facts are silently dropped
    — the one failure mode in the replication design with no error path and no
    observable symptom. It replaces the rule the specification originally named,
    which would have failed the perfectly legal adapter that mints a fresh
    incarnation on every open. Gated on `Capability::REOPEN`.

- `append_stamps_a_recorded_time` catches the store whose recorded time is a
    property of the **read** rather than of the append — a row mapper filling the
    field from the connection's clock because the column was added to the port
    after the schema was written. It asserts presence and stability and nothing
    else: comparing two events' times, comparing a time against a position, or
    checking one against the harness's own clock are all forbidden, because the
    contract states no relationship between recorded-time order and position order
    and a rule that asserted one would state it on the contract's behalf.

- `recorded_time_survives_a_reopen` catches the store that **restamps on
    replay**: one that rebuilds its log from a durable medium carrying the events
    but not the times it recorded them at, so every auditor is handed the time of
    the last restart instead. The one clock reading whose provenance the log itself
    attests is then gone, with no error and no symptom, and the question the field
    exists to answer — which side of midnight did this land — cannot be asked. It
    asserts only that the same event's own value is unchanged. Gated on
    `Capability::REOPEN`.

- `contains_event_id_reports_membership` catches the store that answers a
    membership question **by position alone, ignoring which store minted the
    identity**. `SELECT 1 FROM events WHERE position = ?` is what an adapter writes
    when its table has a position column and no origin columns yet, which is every
    adapter before it implements ingest; it passes every single-store rule in the
    suite, because a store that has ingested nothing only ever holds its own
    incarnation. Against a peer it reports a foreign event as already present
    whenever the local log happens to be at least that long, and the batch carrying
    it is dropped.

- **`batch_positions_follow_slice_order`** — a conformance rule for ES-19's
  second sentence, which nothing checked. `append_returns_last_written_position`
  asks *which position came back* and never *which event got it*, so a store that
  writes a batch backwards and returns the maximum satisfies it on any quiescent
  store. The defect it catches is a multi-row `INSERT` assembled by draining a
  stack, or one that groups a batch by event type to bind one interned type id per
  group and does not notice that grouping is reordering: the batch reads back in
  the wrong order, so a decision that appended `Held` then `Released` replays as
  `Released` then `Held` and the projection is wrong with no error anywhere.

- **`batch_is_not_evaluated_against_its_own_condition`** — a batch can never
  conflict with itself (ES-21), and until now the reference store answered that
  correctly only by accident of implementation order. The defect it catches is the
  per-row conditional `INSERT … SELECT … WHERE NOT EXISTS`, which is a live
  candidate for the append-condition SQL strategy and the only shape a store with
  no interactive transaction can express: carried per row, the guard travels with
  every statement, so the second row of a batch is checked against a store that
  already holds the first. On the canonical DCB uniqueness shape — where the
  condition names the very type being written — such an adapter refuses **every**
  conditional append and passes every other rule in the suite.

- **`dropped_append_future_leaves_no_partial_batch`** — ES-22, and the half of
  cancellation a conformance rule can see. In Rust, cancelling is dropping the
  future, and at the edge that is the *normal* termination path: a client
  disconnect, a CPU limit, a Durable Object eviction, a pod eviction. The defect it
  catches is a batch executed as one statement per row with an `.await` between
  them and no transaction around them — a drop after the first poll leaves rows in
  the log that no caller was ever told about and that no `Result` exists to report,
  because a dropped future produces none. `MemoryEventStore` passes it trivially,
  which is exactly why the reference store cannot answer this question.

- **`arming_a_mid_batch_fault_makes_the_append_fail`** — the rule that makes
  `append_is_atomic_under_a_mid_batch_fault` non-vacuous, and a new specification
  clause (CF-39) behind it. A fixture whose `arm_mid_batch_fault` has an empty body
  passed the atomicity rule for free: no fault, `Ok`, every row present,
  all-or-nothing satisfied — a capability declared, nothing contributed, and a
  green atomicity result for a store that has never been faulted. A fixture
  declaring the capability must now arm a fault its store cannot absorb, so the
  append returns `Err`; a store that can absorb every fault it is able to arm must
  decline the capability and say so. A *forgotten* override was never the hazard:
  the trait's provided body panics and names this mistake.

- **`reissued_conditional_batch_lands_once`** — ES-24's guarantee, made
  checkable. A conditional append whose condition matches its own events is
  at-most-once under verbatim reissue, which is how a caller resolves the outcome
  of a dropped future with no identity, no idempotency key and no new API. The
  defect it catches is a store that writes before it decides: autocommit plus a
  separate probe puts the batch into the set its own condition reads, so the
  **first** attempt is refused while its rows stay down — and a caller following
  the documented resolution procedure reads that refusal as "my write already
  landed", stops, and has written nothing at all.

- **`reissued_unconditional_batch_lands_twice`** — a rule that pins a
  *non*-guarantee, which is unusual enough to say why. ES-24 states that an
  unconditional append has no at-most-once property, and a guarantee whose limits
  are unstated is read as universal: callers write retry loops against the adapter
  they happened to test on. The defect it catches is a content-addressed store,
  or one built to be safe under at-least-once ingest, that hashes
  `(event_type, tags, data)` and quietly refuses a duplicate — it would ship as a
  feature, and it makes the same retry loop double-charge on the next adapter and
  not on this one, with nothing in either CI to say so.

- **`reissued_batch_conditioned_on_other_events_lands_twice`** — ES-24's second
  stated limit, which the clause has carried in prose and given no rule since it
  was written, and which is the *common* shape rather than an exotic corner. A
  decision that reads one thing and writes another — conditioning on
  `CourseCapacityChanged` while appending `StudentSubscribed` — leaves a retry
  indistinguishable from a first attempt, because nothing the retry wrote is in
  the set its own condition looks at. Without it a caller reads the guarantee
  above as "conditional appends are idempotent"; they are not, and the difference
  is one line in the caller's decision model.

- **`append_reports_exceeded_store_limits`** — VT-25's variant, made checkable
  by a fixture that states its store's ceilings (a new clause, CF-40). The
  distinction it protects is a sync runner's: *this event will never fit here,
  park it and tell a human* against *the disk is full, retry*. A runner that
  cannot tell them apart guesses, and a runner that guesses wrong drops an event
  permanently. Four defects are caught, in two pairs of one column configured two
  ways: a payload ceiling and a driver parameter ceiling reported through
  `AppendError::Store` — which is what every adapter does today, because until now
  there was nowhere else to put it — and the same two limits met by storing what
  fits, answering `Ok` with a real position, and telling the caller the whole
  write landed.

- **`condition_guards_carry_independent_boundaries`** — VT-30's rule, and what
  makes VT-27's frozen refusal sound. An application whose decision model is
  assembled from fragments read separately gets one boundary per fragment and is
  told to issue one read per fragment; that is only sound if the boundaries can be
  carried into one condition. The defect it catches is the application-side
  workaround promoted into an adapter: a condition collapsed to `min(p₁…p₄)`. It
  never admits an append it should have refused, so it is *sound* and it is a
  liveness failure — the quiet fragment's stale boundary governs the busy one, a
  consistency boundary that never conflicted starts refusing, and the deployment
  reads the rejection rate as contention. It passes the entire existing
  `condition_after_*` family, because every rule in that family carries one guard.

- **`condition_with_one_guard_behaves_as_today`** — VT-30's compatibility half,
  and the regression the guard refactor invites. The defect it catches is a store
  with two code paths that disagree: an adapter generalising to N guards keeps a
  fast path for one, because one guard is the overwhelmingly common case and a
  `UNION` per guard is pure overhead there — and that fast path is the *old*
  statement, the uniqueness probe written before boundaries existed, kept because
  it was already working while the general path was the one that got reviewed. The
  result is a store whose answer depends on how many fragments the caller's
  decision model happened to read. Its coverage overlaps the single-guard family by
  construction, and `spec/SPECIFICATION.md` VT-30 records that.

- **Seven wrong implementations** in `happenstance-testkit`'s own `tests/`, one
  per new rule and none of them a saboteur: `ReverseOrderBatchStore` (a bulk
  insert that reorders the batch), `PerRowConditionStore` (the guard carried per
  row, rolling back so that it fails ES-21's rule rather than the atomicity one),
  `YieldingRowAtATimeStore` (a suspension point between two rows),
  `PayloadDedupStore` (`ON CONFLICT (content_hash) DO NOTHING`),
  `MinCollapseStore` and `SingleGuardFastPathStore` (the two mirror-image ways a
  guard fold goes wrong), and `NoopFaultFixture` (a declared fault capability whose
  arm does nothing).

- **Three rules for `head()`, 55 → 58 rules** (ES-30, ES-33). `head` became a
  required method of the port at phase 4 and nothing checked it; a required
  method no rule exercises is a signature, not a contract.

  - **`head_of_an_empty_store_is_none`** — a store that holds nothing reports a
    position anyway. `MAX(position)` over an empty table is `NULL`, the driver's
    scalar decode wants a column type that can hold what comes back,
    `IFNULL(…, 0)` is the one-token fix, and `SequencePosition` is a `NonZero`
    newtype whose constructor returns an `Option` that library code may not
    `unwrap` — so `unwrap_or(SequencePosition::FIRST)` is the shortest spelling
    that satisfies every local rule and reports position 1 on a store with no
    events in it. ES-11 prescribes anchoring a paginating read on `head()` at the
    first poll and ES-31 makes "am I caught up?" a comparison against it, so a
    runner starting against a fresh store checkpoints past an event that does not
    exist and the first event ever appended is the one it skips.

  - **`head_is_the_highest_visible_position`** — a head that covers the part of
    the log some default query matches rather than the store. In a two-table tag
    schema there is one joined view, the read path is built around it, and
    reusing it for `SELECT max(position)` is the obvious move; an event carrying
    no tags has no row on the other side of the `INNER JOIN`, so the store
    under-reports its head to every projection runner and every paginating caller
    and the events past the under-reported head are exactly the ones nothing else
    in the deployment tags. The rule asserts a **bound** rather than an equality
    against what `append` returned, because an adapter buying ES-10's visibility
    invariant with `xid8` + `pg_snapshot_xmin` reports a frontier and does not
    satisfy read-your-own-writes — ADR-0013 §4 has the measurement and the
    argument.

  - **`head_advances_across_two_handles`** — a handle that answers `head()` from
    the position its own last `append` returned. A field, a session variable, or
    Postgres' `currval()`, which is session-scoped by documentation and is
    therefore the version of this defect the database hands you ready-made. It is
    exactly right against a single handle, which is every test anybody writes
    before they have a connection pool, and stale the moment one store is reached
    two ways — which is every deployment with a pool. It is the second of the two
    places one cached head gets spent: `CachedHeadFixture` spends it on the
    condition probe, `LastWrittenHeadStore` on the head itself, and the two are
    separate registry rows because a mutant with two defects evidences neither.

- **Three rules for the identifier edges, 58 → 61 rules** (VT-1, VT-15, VT-17).
  Every one of them writes an identifier the rest of the suite does not, because
  the middle of a range is what every other rule exercises and a lossy mapping
  only looks total there.

  - **`tags_differing_only_by_unicode_normalisation_are_distinct`** — a tag
    column under a normalising or case-insensitive collation.
    `CREATE COLLATION … (provider = icu, deterministic = false)` is one line and
    is what somebody reaches for when a search stops matching an accented word;
    a normaliser called in the row mapper "because tags should be canonical" is
    the same defect written by hand. `"café"` in NFC and in NFD render
    identically in every console, so a macOS client and a Linux client writing
    the "same" tag silently stop conflicting — two consistency boundaries where
    the application intended one, with no visible cue at all — and the tag read
    back is no longer the tag written, which breaks byte-faithful replication.

  - **`tags_may_repeat_a_key`** — a tag index shaped as a key-to-value map. A
    `JSONB` object, a `HashMap<String, String>` column, or a side table under
    `UNIQUE (event_id, key)` written with `ON CONFLICT DO UPDATE`: all three are
    natural schemas for something the contract itself invites you to read as a
    pair, and all three keep one value per key.
    `Tags::from_pairs([("tenant", "a"), ("tenant", "b")])` is a **two**-element
    set, because deduplication is on the whole `key:value` string. The event
    stays in the store and stops matching one of the two queries that should
    select it, so on a 4,200-tenant shared log the tenant whose tag was dropped
    stops seeing its own events and nothing anywhere reports a fault.

  - **`append_preserves_event_type_and_tags_byte_for_byte`** — an adapter that
    trims an identifier, because a trailing space "must be a typo". `TRIM()` in
    the insert or `value.trim()` in the row mapper moves the decision about what
    an identifier *is* out of the application and into the store, and the value
    the caller wrote is then no longer in the log, so nothing downstream can
    detect what happened. Kestrel Rotor replicated `turbine:HW2-A14 ` with a
    trailing space; `Tag::new` accepts it, `contains_all` is a strict merge-scan
    on equality that does not match the unpadded tag, and a lot-recall query
    silently missed a turbine. `append_preserves_event_payload` cannot see any of
    this: the identifiers it writes are `"A"` and `"course:c1"`, which are fixed
    points of every transformation an adapter might apply.

- **Six mutants, and the eighth `Defect` step that two of them needed.**
  `EmptyHeadIsFirstStore`, `DefaultQueryHeadStore`, `NormalisingTagStore`,
  `KeyedTagMapStore`, `TrimmingIdentifierStore` and `LastWrittenHeadStore` are
  the compiled wrong implementations for the six rules above, one rule each.
  `Defect` gained `head_of`, so a mutant of `head` is one step from correct in
  the same way a mutant of the read path is; `correct::head_of` had been written
  as a free function against exactly that possibility and says so.
  `contains_event_id` deliberately did **not** become a step: no rule calls it,
  so a defect there would be a claim nothing evaluates.

- **`happenstance-testkit`'s crate page now tells an outside author how to
  conform, in six steps.** *Writing a projection adapter from outside this
  workspace* names the two dependencies and which section each belongs in, says
  where the `ProjectionProbe` impl must live and what the orphan rule answers if
  you put it in `tests/`, and says why the expansion reaches the fixture trait
  through a hidden `__private` module you never name. **No item became `pub` and
  no rule changed**, so this is not a MINOR event on the bar this crate's version
  is a promise about — the surface was already complete, and what was missing was
  the page that says so.

- **`examples/outside-projection-adapter/` — the page's falsifier, kept in the
  tree.** A `publish = false` workspace member implementing `ProjectionStore` and
  `ProjectionProbe` from the rendered documentation alone, passing every rule in
  `for_each_projection_store_rule!` — one of them as a declared skip carrying its
  own stated reason — with a checkpoint-only sibling beside it that
  `commit_is_atomic_with_the_read_model` rejects by name. It is the only crate in
  the workspace where the orphan rule and the non-dev dependency graph behave as
  they do for a stranger, which is what makes it able to fail the wrong version
  of that placement decision: `cargo tree --edges normal` over it reaches
  `happenstance-core` and nothing else.

- **A gate step that reads the documents a consumer reads, and fails when they
  state a rule count this workspace does not have.** `cargo xtask
  lint-rule-counts`, mandatory in `cargo xtask ci` and in the story-grain
  `affected` gate. Every other step in the gate holds code to a document; this
  one runs the other way, because the failure it catches had already happened
  four times in three file formats at once — the crates.io README, the crate
  page's feature list, the manifest comment beside the feature, and the
  changelog entry for the outside-author example all said the projection suite
  was two rules of seventeen, or sixteen, through the commits that made it
  seventeen. `cargo package --list` proves the README is *inside* the artifact
  (D11); nothing proved it was *true*, and three consecutive audits raised it as
  a finding rather than a red build.

  It reads a cardinal — digits or words, `eighty-nine` included — qualifying
  `rule` or `rules` inside a paragraph about the suite, and compares it against
  the rule files themselves. `one test per rule` is a rate and is skipped;
  `CHANGELOG.md` is excluded, because a released entry that was true when it was
  written must not be rewritten to keep a check green. The counts come from the
  same parse CF-29 and `spec-trace` use, so landing a rule moves the bar with no
  edit here.

### Changed

- **The gate now holds the projection family's proof-artefact names, and harness
  parity is enforced by a test rather than by review.** `cargo xtask ci`'s *each
  phase's proof artefacts* step asserts the projection mutant registry's
  meta-tests and the new harness-parity target out of `cargo test -- --list`
  **before** running them, so renaming, `#[ignore]`-ing or emptying one of them
  fails the gate by name instead of exiting 0 with nothing to say. Each
  `happenstance-testkit` row now prints **its own** registry's row count; it used
  to select the count by package, so a second row in that package would have
  printed the event-store registry's number beside the projection target.

  The parity guard is `crates/happenstance-testkit/tests/projection_harness_parity.rs`.
  It takes the rule names from `for_each_projection_store_rule!` and asserts that
  no harness source contains one as an identifier and that each of the three
  carries exactly one `projection_store_conformance!` invocation. A harness that
  listed rules by hand type-checks exactly as well as a generated one, so the
  mandatory `wasm32` check could not have seen it and a reviewed `rg` could not
  have failed twice.

- **`unstable-projection` exists, and the promise at the top of this file is now
  true.** `ProjectionStore`, `ProjectionId`, `Checkpoint`, `Authority`,
  `CommitError`, `ResetError`, `SendProjectionStore`, `ProjectionProbe` and
  `MemoryProjectionStore` are behind an off-by-default feature on
  `happenstance-core`; `cargo add happenstance-core` no longer hands you the
  projection port, and a build that names one of those items without the flag
  fails to compile instead. `conformance` implies it, so an adapter author running
  the projection suite still writes one flag. `memory` does **not** — the memory
  projection store needs both, because it implements the port the gate is on.
  Nothing else in the crate changed shape, and opting back out is deleting the
  flag.

  **The reason is not that nothing tests it.** All seventeen conformance rules
  §4.11 assigns to an adapter's own suite are written and drive the port, a store
  that writes a checkpoint without its read model fails one by name, and two
  structurally unlike batch shapes pass all of them. The reason is the bar §4's PS-2 sets for *freezing* it
  — two adapters at opposite ends of the batch-shape axis — and both shapes that
  clear the suite today are instruments this workspace wrote. What retires the
  exemption is that same suite green against a projection adapter over storage
  this workspace does not control. The module header states it where the compiler
  error sends you.

- **Every `PS` clause's rule citation is now checked, and §4's clause count moved
  by one.** `cargo xtask spec-trace` used to abstain on the whole `PS` family
  because the projection suite did not exist; it does, so the exclusion went, and
  ten citations that had never been resolved by anything were dispositioned —
  three were parser artefacts naming a doctest annotation, a probe method and a
  projection callback rather than rules, and seven are rules that genuinely are
  not written yet and now say so. **PS-38** is new
  ([ADR-0030](references/adr/0030-the-checkpoint-reports-the-commits-that-happened.md)):
  a successful `commit` MUST advance the checkpoint, and an id no commit has named
  MUST read as `NeverRun`. Four rules already enforced that and no clause stated
  it. No `[FROZEN]` sentence was edited — PS-1, PS-19, PS-21 and PS-22 are
  byte-identical, and each gained a recorded finding instead.

- **`EventStore::append`'s documentation no longer offers the returned position
  as a follow-up `AppendCondition::after`.** It never was one: positions may be
  gapped, and a second writer may hold a position below the one you were handed
  and never showed you, so a condition built from it asserts something the caller
  has not read. The sound `after` comes from a read — `read_decision_model`, or
  `AppendCondition::after_opt` over what that read returned. ES-19 has forbidden
  this since it was frozen; the doc comment was recommending it anyway. If you
  followed the old sentence, the condition it produced was weaker than it looked.
- **`Event::into_parts` is documented as what it is.** Its summary claimed it
  avoided "a clone in adapter write paths", which no adapter can do: `append`
  takes `&[Event]`, so no store implementation ever owns an `Event` and none can
  reach the method. It is for callers and for the typed layer's wire encoders,
  and an owning adapter clones — cheaply, since the payload is a `Bytes` refcount
  bump.

- **`event_store_conformance!` takes `fixture =`, not `factory =`, and the
  expression must now build a `Fixture` rather than a store.** There is no
  deprecated arm: nothing in this workspace is published yet, and this is the
  last release in which that is true.
- **A rule's signature changed with it, which matters to anyone who wrote their
  own emitter** — CF-23 makes that a documented extension point, so this is a
  break, not an internal detail. A rule is now
  `<F: Fixture>(open: impl AsyncFn() -> F) -> RuleOutcome`; the hoisted item is
  `async fn __conformance_fixture()`, not `fn __conformance_store()`; and the
  emitter must report what comes back — `.report(::core::stringify!($name))`, or
  `.skip_line(…)` on a target with no stdout. `RuleOutcome` is `#[must_use]`, so
  an emitter that drops it warns, which is an error in any workspace that denies
  warnings. The worked emitter is in
  `crates/happenstance-testkit/tests/local_conformance.rs`, and the contract is
  written out at the top of `crates/happenstance-testkit/src/registry.rs`.
- **The contract crate is now `happenstance-core`; `happenstance` is the typed
  layer** ([ADR-0006](.kb/decisions/0006-bare-name-to-the-typed-layer.md)). Today
  `happenstance` re-exports the contract unchanged, so it is published from the
  start and `cargo add happenstance` is true throughout. Adapter authors should
  depend on `happenstance-core`.
- `clippy::todo` and `clippy::unwrap_used` are denied workspace-wide rather than
  allowed and warned. All six skeleton crates carry a scoped `#![allow]` naming
  the phase that removes it.
- `tokio` is a real workspace dependency rather than a dev-only one:
  `happenstance-sqlite` names `JoinError` and `JoinHandle` in its public error
  type and its read stream, and `happenstance-postgres` reaches it through
  `sqlx`'s `runtime-tokio`. None of that is in the published graph, all three
  publishable crates are unaffected, but the manifest had said otherwise.
- **`cargo xtask ci`'s `tests` step now passes `--show-output`, and this is
  user-visible in every adapter's CI too.** libtest suppresses a *passing*
  test's stdout, so CF-18's `SKIP <rule>: <reason>` lines — the whole
  capability-skip reporting machinery, and the thing that tells an adapter
  author a rule did not run rather than passed — were being written into a void.
  What it detects: a suite that reports green while silently skipping rules.
- The optional wasm32 feature-powerset step and the nightly `--cfg docsrs`
  rustdoc step now both name `happenstance-testkit`. The powerset one compiles
  the `proptest`-feature-on-wasm32 combination that `fixtures::strategies`'
  second `cfg` condition exists for — a feature is not target-scoped, so
  `--all-features` sets `proptest` on a target where the crate is not in the
  graph at all, and nothing was checking that the guard held.

- **The wire format changed, and anything written under `serde` before this
  release is a different document now** ([ADR-0016](.kb/decisions/0016-the-wire-format.md)).
  There is no compatibility arm and none is offered: nothing publishable has
  shipped and no peer is deployed, so this is the last release in which that
  is true. Concretely — `Event`, `QueryItem` and `Guard` previously omitted a
  field that carried its default; every field is now always written, on both
  ends. `Query` gains a shape it never had: `Query::All` serialises as the
  externally tagged `"All"` where it used to be JSON `null`, and
  `Query::Items(..)` as `{"Items":[...]}`. `StoreId` serialises as a
  32-character lowercase hex string in JSON, not an array of sixteen
  integers, and rejects anything else — including the string it was
  previously accepting with separators, `0f1e2d3c-...`, which now fails to
  parse. Event and metadata payloads serialise as base64, not as an array of
  per-byte integers. `ReadOptions` no longer implements `Serialize` or
  `Deserialize` at all — it never crossed the wire correctly, and phase 5
  stopped pretending it did rather than fix an encoding nothing consumed.
  `happenstance-sync` gains `wire::Envelope<T>`, the one type this workspace
  puts on a wire: it carries a `format_version` next to the message and is
  the only place a peer should look to find out whether it can read what it
  was just sent.

### Fixed

- **`MemoryProjectionStore::default()` handed every instance the same identity,
  which disabled the foreign-batch check.** The struct derived `Default`, and the
  derive fills the per-instance `stamp` with `0` while the counter starts at `1`
  — so two stores built with `default()` compared equal, `b.commit(a.begin(), ..)`
  and `b.reset(a.begin(), ..)` were both *accepted*, and rows and checkpoint were
  mutated by a batch the receiving store never opened. `CommitError::ForeignBatch`
  and `ResetError::ForeignBatch` were unreachable through that constructor while
  the tests, which all used `new()`, stayed green. `Default` is now hand-written
  as `Self::new()`, mirroring `MemoryEventStore`, and
  `commit_rejects_a_foreign_batch_from_default_stores` plus its `reset` twin fail
  on the derive. This matters more than an ordinary bug: this store is the oracle
  a failing adapter is presumed wrong against.

- **`cargo doc -p happenstance-core` failed on the crate's *default* feature set
  while both existing doc steps passed.** `MemoryProjectionStore`'s page linked
  `ProjectionProbe::READS_THROUGH_BATCH`, an item gated on `conformance`, and
  `rustdoc::broken_intra_doc_links` is `deny` — so the configuration a consumer
  gets from `cargo add` was a hard error, invisible to `--all-features` (the gate
  is open, the link resolves) and to `--no-default-features` (the page is never
  rendered). The link is now spelled plainly, and a third gate step,
  `documentation (default features)`, builds that configuration so the blind spot
  cannot reopen. Same defect class as D13, one feature axis over.

- **`happenstance` and `happenstance-core`'s READMEs promised "MSRV 1.85,
  checked in CI".** Phase 2 raised the floor to 1.97.1
  ([ADR-0029](.kb/decisions/0029-msrv-raised-to-1-97-1.md)) and neither README moved
  with it, so the one artefact `cargo package` ships to a reader who has not
  cloned the repository carried a compatibility promise twelve minor versions
  below the manifest's own `rust-version`. Nothing checks a README's prose
  against a manifest, which is why it survived a phase: the gate asserts the
  file is *present* in the package, not that it is true.

- **`cargo xtask spec-trace` rendered a clause whose rule is a meta-test as
  though it were checked, and it is not — not by `spec-trace`.** `collect_rules`
  scans `suite.rs` only, so the CF clauses whose rules live in
  `happenstance-testkit`'s `tests/` resolved to nothing and §7.2 printed a cell
  that *looked* verified. `rules_of` now classifies `meta-test` as `elsewhere`,
  beside `unit test` and `compile test`, so those cells render in the clause's
  own words and say plainly that the checker did not look. What it detects: the
  same staleness class this phase has already fixed twice — a citation that
  passes a range check while pointing at nothing.

- **`MemoryEventStore::append(&[], Some(&condition))` returned
  `ConditionViolated` where it should return `NoEvents`** (D8, ES-20, CF-11).
  Which of the two you got depended on what the store happened to hold, so two
  conformant adapters could disagree about the same call — and
  `ConditionViolated` is the DCB concurrency signal, documented as *rebuild the
  decision model and retry*, so a caller whose retry loop branches on
  `is_condition_violated()` never terminated. An empty batch is the caller's own
  bug and will still be empty next time. The emptiness check now precedes the
  condition check and is taken *above the lock*, because it is a precondition on
  the argument rather than a question about the store. `NoEvents` is now
  documented on `EventStore::append`, which it was not.
  `empty_batch_is_refused_before_the_condition_is_evaluated` is the rule, and
  `ConditionBeforeEmptinessStore` — the old order — is the mutant that fails it.
  The same ordering had been copied into `LocalMemoryEventStore` deliberately
  and into the mutant registry's correct core by accident; all three are fixed.
- **`condition_rejection_leaves_store_unchanged` passed for a store that showed
  nothing.** It compared two reads for equality, and two empty reads are equal.
  It now asserts that both appended events are visible first — the same
  non-vacuity anchor `read_defaults_to_ascending_order` carries, for the same
  reason — and `InnerJoinTagStore` fails it.
- **Five ordering rules were satisfiable by the wrong index.**
  `query_all_matches_every_event`, `read_defaults_to_ascending_order`,
  `read_backwards_reverses_order`, `read_limit_truncates` and
  `positions_are_strictly_monotonic` appended event types in *ascending*
  alphabetical order, so insertion order and type order were the same sequence
  and an adapter answering from a covering index on `(type, position)` — the
  first index anyone adds, and one the planner will use with no outer sort —
  passed all five while returning its own order. They now append descending
  types (`"Cee"`, `"Bee"`, `"Ay"`). **An adapter pinning the testkit and taking
  this bump should expect these five to go red if it orders by anything but
  position**; that is the defect they now detect, not a change of contract.
  `SortByEventTypeStore` is the registered mutant.
- **`query_items_are_or` could not tell a union from a concatenation.** No event
  matched more than one query item, so returning each item's matches in turn
  passed it. One event now matches both items, and `ItemsAreAndStore` is the
  registered mutant for the other half.
- **A fixture declining `SECOND_HANDLE` no longer buys a green suite.** It is a
  MUST (CF-16), not a trade, and the capability constant could not tell the two
  apart — so an adapter author meeting a red
  `two_handles_observe_each_others_appends` could decline the capability and get
  a pass plus one `SKIP` line. The rule now fails, quoting the fixture's own
  stated reason. `REOPEN` is unaffected: it is a genuine `SHOULD` and still
  reports a skip.

- **A declined capability was reported nowhere on `wasm32-unknown-unknown`** —
  the one target the two-flavour port design exists for, and the only one whose
  conformance harness CI executes rather than type-checks. `println!` is a silent
  discard there: that target's `std` has no host stdio and declares no import
  that would give it one, and `wasm-bindgen-test` hooks `console.*` rather than
  `println!`. Measured under `wasm-bindgen-test-runner --nocapture` before and
  after. `RuleOutcome::skip_line` is the sinkless half that fixes it, and
  `__emit_wasm` routes it to `console_log!` — resolved through the caller's own
  `wasm-bindgen-test`, so the testkit gains no dependency.
- **The one test guarding the two-flavour design could not fail.**
  `read_stream_is_send` asserted `Send` on a *concrete* stream, where auto-trait
  leakage satisfies it whatever the trait promises — it passed unchanged with
  `Send` struck from the derivation attribute entirely. It is replaced by two
  generic tests, and it takes two: writing the bound at the definition fixes the
  leakage, but under the `async fn read(..) -> Result<impl Stream, E>` refactor
  the outermost item is the *future*, so an assertion on the call's result is
  discharged against the future while the stream stays `!Send`. Only
  `spawns_from_generic`, which holds a read across an await inside a real
  `tokio::spawn`, rejects that.
- **`ADR-0001`'s provisional marker is lifted**, against the condition its own
  banner named. The full proof — a real `!Send` adapter — is still the Cloudflare
  work, and the banner now says which half is settled.

- **The published `.crate` contained no licence text and no README** (D11). Both
  licence files lived at the repository root, and Cargo packages only what is
  inside the crate directory — so every crate would have shipped
  `MIT OR Apache-2.0` in its metadata and nothing in the tarball.
- **The README never compiled** (D10). Its Quick start used `?` and `.await` at
  the top level, and the command-loop example referenced a `store` that was never
  defined. Both are now compiled as doctests.
- **`cargo doc --no-default-features` failed** (D13). Three intra-doc links named
  `MemoryEventStore`, which does not exist without the `memory` feature, and
  rustdoc treats a broken intra-doc link as a hard error rather than a warning.
- **The `serde` feature depended on `serde/alloc` arriving transitively** (D12)
  through `bytes/serde`, which is free to stop providing it in a patch release.
- **The specification's §7.1 summary had been wrong since the document was
  assembled.** It totalled 137 `[FROZEN]` / 41 `[PROVISIONAL]` / 14 `[DEFERRED]`
  / 1 `[NON-NORMATIVE]`, while §7.2's own rows aggregate to 132 / 46 / 13 / 2 —
  so it disagreed with the table twenty lines below it and with §1.3 six thousand
  lines above it. Both miscounts inflated `[FROZEN]`. Regenerating it also removed
  thirteen phantom conformance-rule names that were ordinary words in code
  formatting, and surfaced six pairs of rules named differently by §6 and §3.
- **The gate denied no rustdoc lint.** `RUSTFLAGS: -D warnings` reaches every
  `rustc` invocation and no `rustdoc` one, so the documentation step had been
  reporting warnings and exiting 0. Both documentation steps now set
  `RUSTDOCFLAGS`, and the three warnings this exposed are fixed.
- **Nothing in CI installed a nightly toolchain**, so the `docsrs` step's probe
  failed and it printed `skipped` on every runner while two comments and the
  runbook asserted it was running.
- Documents that the `happenstance-core` rename had inverted rather than merely
  dated — including a module that restated the "no `serde` in the contract crate"
  constraint against the crate whose entire purpose is encoding, and an accepted
  ADR linking to a source path that no longer exists.

- **A bare `Event` with no tags could not be read back under `postcard`, and
  next to another value in the same buffer it decoded to the wrong value
  instead of an error** (D1). An empty `tags` field and an omitted one are the
  same eight bytes in postcard's format, which has no field names to tell them
  apart by, so a zero-tag event either failed to decode on its own or, with a
  neighbour in the buffer, quietly consumed that neighbour's bytes and
  produced a different, valid-looking `Event`. Every field that used to be
  skipped when it held its default is now always written, which is what makes
  the boundary between one value and the next unambiguous.
- **`{"guards":[{}]}` and `{"guards":[{"query":null}]}` both decoded to an
  `AppendCondition` that matched every event in the store** (D6). Both are
  what a `Guard` missing its `query` field defaulted to, and the default for
  an append condition's query was `Query::All` — so the most destructive value
  the protocol can express was also the one a peer produced by leaving a field
  out, whether by a bug or by economy on the wire. `Guard::query` is no longer
  optional on the wire: an append condition now has to name what it is
  guarding, and a document that omits it is rejected rather than decoded.

[Unreleased]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v1.0.0-rc.1...HEAD
[1.0.0-rc.1]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.9.0...v1.0.0-rc.1
[0.9.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.6...v0.5.0
[0.4.6]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.5...v0.4.6
[0.4.5]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.4...v0.4.5
[0.4.4]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.3...v0.4.4
[0.4.3]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Wet-Ink-Corporation/happenstance/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Wet-Ink-Corporation/happenstance/releases/tag/v0.2.0
[0.2.0-alpha.1]: https://github.com/Wet-Ink-Corporation/happenstance/commits/main
