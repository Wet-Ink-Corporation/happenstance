# happenstance-workerd-harness

Runs every event-store conformance rule, and every rule of `happenstance-sync`'s
ingest, write-group and sync peer families, and every projection rule, against `happenstance-cloudflare` inside `workerd`, through a real
Durable Object. The gate runs the same rules against a
`node:sqlite` shim, which takes `workerd`'s four statement limits but none of the
platform's other properties, so this harness checks conformance on the real
runtime. It also measures where that
runtime's SQLite refuses a statement. Never published.

It is the `workerd` job in `.github/workflows/ci.yml`, a sibling of `gate`, and
it has two legs over one Worker:

- **local**: `@cloudflare/vitest-plugin` runs `workerd` itself, at the
  version `package-lock.json` pins.
- **deployed**: the same Worker deployed to a Cloudflare account and driven over
  HTTPS by `deployed.mjs`.

Both legs also run the **SQLite round trip** (#130): a native SQLite store, in
this crate's `tests/sqlite_round_trip/`, replicating through the object's
`/sync/pull` and `/sync/push` over real HTTP with `hyper`, against
`wrangler dev` locally and against the deployed Worker. `round-trip.sh` runs
it, strictly, in both. Its client reads the platform's own answers while a
fresh Worker lands (`platform-miss.mjs`'s signatures, matched exactly) as
`Transient`, so an edge waits them out; the tests' direct calls go through a
three-attempt retry for the same reason. The object's own 404s never match
and stay `Stop`.

## Running it locally

You need Node 22+, the wasm32 target (`rust-toolchain.toml` installs it), and
`worker-build` at the `worker` crate's version:

```console
$ cargo install worker-build --version 0.10.0 --locked
$ cd harness/workerd
$ npm ci
$ npm run build        # worker-build --release, into build/
$ npx vitest run       # the rules, then the wall probe
$ npx vitest run test/limits.test.ts --reporter=verbose   # the probe's report
$ npx vitest run test/restart.test.ts --reporter=verbose  # across a restart (~15 s)
$ npx vitest run test/idle.test.ts --reporter=verbose     # idle eviction (~15 s)
$ npx vitest run test/remint.test.ts --reporter=verbose   # the re-mint leg's local half
$ npx vitest run test/transaction.test.ts --reporter=verbose  # transactionSync's properties
$ npx vitest run test/read-cost.test.ts --reporter=verbose   # the rows reads and guards bill for
$ npx vitest run test/write-cost.test.ts --reporter=verbose  # the statements and rows an append takes
$ npx vitest run test/pull-memory.test.ts --reporter=verbose  # the memory one pull holds
$ npx vitest run test/backup.test.ts --reporter=verbose  # a log exported, restored into a second object, compared
$ npx vitest run test/push-memory.test.ts --reporter=verbose  # the memory one push holds
$ npx vitest run test/append-in-transaction.test.ts --reporter=verbose  # an append inside the caller's transaction
$ npx vitest run test/footprint.test.ts --reporter=verbose   # the bytes an event takes on disk
$ npx vitest run test/ingest.test.ts test/ingest-cold.test.ts --reporter=verbose  # the ingest family, warm and cold
$ npx vitest run test/write-group.test.ts test/write-group-cold.test.ts --reporter=verbose  # the write-group family, warm and cold
$ npx vitest run test/sync-peer.test.ts --reporter=verbose        # the sync peer family, and the mounted routes
$ npx vitest run test/projection.test.ts --reporter=verbose       # the projection family, and an eviction
$ npx vitest run test/ingest-classes.test.ts --reporter=verbose    # F's D7 classes, by an identical retry
$ npx vitest run test/ingest-ceiling-bisect.test.ts               # the bisection, without a runtime
$ npx vitest run test/ingest-ceiling.test.ts --reporter=verbose    # the ingest ceiling (~2 min)
```

`package.json`'s `overrides` holds one transitive package, `ws`, at a version
without known advisories; drop it once `miniflare` asks for a fixed one.
Regenerate the lockfile with npm 11 (`npx npm@11 install --package-lock-only`),
because npm 10 has crashed resolving it. `npm ci` works with either.

To drive the deployed path without deploying, run `wrangler dev` and point
`deployed.mjs` at it:

```console
$ printf 'HARNESS_TOKEN=local\n' > .dev.vars
$ npx wrangler dev --port 8799 &
$ HARNESS_TOKEN=local node deployed.mjs http://127.0.0.1:8799 local-1
$ HARNESS_TOKEN=local HIBERNATE_WAIT_MS=12000 node deployed-restart.mjs http://127.0.0.1:8799 local-1
$ HARNESS_TOKEN=local node deployed-ingest.mjs http://127.0.0.1:8799 local-1
$ HARNESS_TOKEN=local ./round-trip.sh local http://127.0.0.1:8799 local-1   # the SQLite round trip
```

The round trip's live tests are `#[ignore]`d, so `cargo test` alone runs only
its eight offline tests; `round-trip.sh` passes `--ignored` and sets
`WORKERD_HARNESS_URL`, `WORKERD_HARNESS_RUN` and (from the environment)
`HARNESS_TOKEN`, which the tests read and refuse to run without.

## How it fits together

| File | What it is |
| --- | --- |
| `src/object.rs` | The `#[durable_object]` class. It routes `/rules`, `/rule/<name>` and `/probe`, and clears the object's storage after each rule or probe. It builds no adapter; `src/fixture.rs` does. |
| `src/dispatch.rs` | The emitter. `for_each_event_store_rule!` expands into a `match` from rule name to rule. The name list comes from the same enumeration through the testkit's `__rule_names` callback, so a rule missing from the `match` fails as `no such rule` instead of disappearing. |
| `src/fixture.rs` | Where the adapter is built, the way a production class builds it: `SqlStorage::from_state`, then `CloudflareEventStore::namespaced`, migrated before the first handle. One fixture instance is one log under its own `TableNamespace` in the object's single database. That is how two rules that open two isolated stores at once run inside one object. |
| `src/probe.rs` | Phase A of `experiments/durable-object-limits`, run on this runtime. |
| `src/incarnation.rs` | The nonce each construction of the object, and each wasm instance, names itself with: how a run proves a restart happened. |
| `src/restart.rs` | The cross-restart rules: a before-half and an after-half per rule, the evidence carried between them, and the three wrong stores with the registry of exactly what each fails. |
| `src/object/restarts.rs` | The `/restart/...` routes, and the store an object instance holds between the halves. |
| `src/idle.rs` | `IdleHold`: a store, and optionally a read stream opened and advanced by one event, parked inside one future the object owns and polls by hand. No task, no timer, no promise. |
| `src/object/idling.rs` | The `/idle/arm?stream=none\|held` and `/idle/release` routes. |
| `src/remint.rs` | The re-mint leg's ledger, carried across a bookmark restore, and its verdict. |
| `src/ingest.rs`, `src/ingest/fixture.rs` | The ingest family's fixture: one log per `TableNamespace`, the store built once per instance by the published `CloudflareIngestStore::namespaced_from_object_state` over the object's own `DurableObjectState`, and SY-30's mid-group fault armed by a `BEFORE INSERT` trigger on the namespace's event table. |
| `src/ingest/dispatch.rs` | The ingest emitter: `for_each_ingest_store_rule!` into a `match`, the names from the same enumeration. A rule's `Violation` is a value, answered `422 violated`; a fixture that could not be opened is a harness fault, never a verdict. |
| `src/ingest/classes.rs` | The census of F's D7 failure classes: each reachable ingest failure provoked, the identical call retried on the same object, and the class judged by the retry. |
| `src/ingest/ceiling.rs` | One attempt of the ingest ceiling: `n` foreign events of one shape in one call. |
| `src/object/ingesting.rs` | The `/ingest-rule/<name>`, `/ingest-ceiling/<shape>?events=<n>` and `/ingest-class/<case>` routes; `/ingest-rules` lists the family. Apart from `/rules`, because both families name their declension check alike. |
| `src/pull_memory.rs`, `test/pull-memory.test.ts` | What one pull over a log of 1 MiB events holds in memory (#566): the growth of the wasm instance's own memory across the pull, held under 16 MiB. `/pull-memory/seed?events=<n>` and `/pull-memory/pull` in `src/object/syncing.rs`. |
| `src/object/backing_up.rs`, `test/backup.test.ts` | The restore drill (#557): one object's log exported as a full and an incremental file, restored into a second object, and compared event by event. A target that holds other events is refused and left alone. `/backup/{seed,export,restore,compare}`. |
| `src/object/backing_up/pieces.rs`, `backup-run/`, `test/backup-run.test.ts` | The same at the size of a real log, on a deployed object, started by hand (#805): see [`backup-run/README.md`](backup-run/README.md). Files cross in pieces: `/backup/{stream,check}`, and `?checked` on `restore` and `compare`. |
| `src/push_memory.rs`, `test/push-memory.test.ts` | What a push holds in memory (#591): a SQLite device's most heavily tagged write, and a body of one-byte tags at the request cap, together held under 100 MiB. `/push-memory/one/<position>/<tags>/<tag length>` and `/push-memory/push/<batch bytes>` in `src/object/syncing.rs`. |
| `src/object/reminting.rs` | The `/remint/seed`, `/remint/lose` and `/remint/after?mode=remint\|control` routes. |
| `src/read_cost.rs`, `src/object/costing.rs` | The queries whose rows read are counted (#553, #554), and the `/read-cost/read/…` and `/read-cost/append/…` routes that run them through the adapter, beside `/read-cost/watermark` (#666). `worker.mjs` meters them, because `rowsRead` is on the runtime's cursor and the adapter does not hand its cursors out. |
| `test/read-cost.test.ts` | Each query and guard over a log and over one four times as long: a read's rows must grow with its result and not with its square, and an anchored guard's and a watermark's must not grow at all. |
| `test/write-cost.test.ts` | One batch at one tag an event and at many: its statements must not grow with its tags, nor its rows written past eight an event. It also reports how long 25 batches of 1,024 take. |
| `test/footprint.test.ts` | The object's own `databaseSize` after 25,600 events, held under 300 bytes an event. `experiments/durable-object-footprint` splits it by table. |
| `worker.mjs` | The entry point, in JavaScript on purpose. See below. It also answers `/read-cost/…` (above), `/bookmark/current` and `/bookmark/restore`, the bookmark calls the `worker` crate does not bind, and `/transaction-probe/<case>`, which drives `ctx.storage.transactionSync` without the crate's binding, so the primitive itself is what is measured. And `/failing-rule/<name>`, which fails a rule on purpose. |
| `test/conformance.test.ts` | One `it()` per rule, each against its own object. |
| `test/conformance-cold.test.ts` | The same rules, each on an object primed and then evicted first. |
| `test/restart.test.ts` | The cross-restart rules: evicted (every subject), the no-restart control, and hibernated (the adapter). |
| `test/remint.test.ts` | The re-mint leg's refusals, and the pin that local `workerd` implements no restore. |
| `test/transaction.test.ts` | The `transactionSync` properties the `cfg(test)` ingest store's `node:sqlite` model assumes: a throw rolls back rows and `sqlite_sequence` and is rethrown, a return commits, `UPDATE OR IGNORE … RETURNING` answers no row on a conflict, and `exec` refuses `SAVEPOINT` and `BEGIN`. The routes are `/transaction-probe/<case>` in `worker.mjs`. |
| `src/append_in_transaction.rs`, `test/append-in-transaction.test.ts` | An append inside the caller's own `transactionSync` (#555), routed `/append-in-transaction/<subject>`: `append-sync` must hold, and `spawned-append`, which bridges the `async` append with a spawned task, must be refused because its event survives the rollback. |
| `test/failing-rule.test.ts` | The failure path: a rule failed on purpose reports its assertion, and the next object still runs. |
| `test/idle.test.ts` | Idle objects holding the adapter, left alone for 12 s and for 8 s, and the timer control (`/idle-control/` in `worker.mjs`). |
| `test/ingest.test.ts`, `test/ingest-cold.test.ts` | One `it()` per ingest rule, each on its own object, warm and on a primed and evicted object. Every rule must answer `ran`. |
| `src/write_group.rs` | The write-group family (#420, SY-39): its names from `for_each_write_group_rule!`, run through the ingest dispatcher's opener on the same ingest fixtures, routed `/write-group-rules` and `/write-group-rule/<name>`. No declension check: the one gated rule, on interleaved appends, is declined and named in the tests. |
| `test/write-group.test.ts`, `test/write-group-cold.test.ts` | One `it()` per write-group rule, each on its own object, warm and on a primed and evicted object, where a second instance's `migrate` must find both write-group columns and add neither. Every rule must answer `ran` but the one the fixture declines, which is named. |
| `src/projection.rs`, `src/object/projecting.rs` | The projection family (#453): its names from `for_each_projection_store_rule!`, run over `CloudflareProjectionStore` in the object's own storage, routed `/projection-rules` and `/projection-rule/<name>`. |
| `src/projection/cases.rs` | Cases beside the projection rules, routed `/projection-case/<case>`: a commit nested in the caller's own `transactionSync` beside an `append_sync`, statements with the wrong number of values, checkpoints at positions past 2^53, and a commit read back by a new instance. |
| `src/projection/beside.rs` | A projection applied beside an append with `happenstance::project_appended` (#804), and `read_sync` in the caller's transaction (#803), routed `/projection-case/save-and-project` and `/projection-case/read-in-transaction`. `/read-cost/save` meters the same save, with `?view` and without. |
| `test/projection.test.ts` | One `it()` per projection rule, each on its own object, and the cases. Every rule must answer `ran` except the two PS-12 gates, which are named. |
| `test/ingest-classes.test.ts` | The D7 census, strict: `trigger-abort` and `missing-schema` must hold, `storage-full` must hold or be unreachable. |
| `test/ingest-ceiling.test.ts`, `test/ingest-ceiling-bisect.test.ts` | The ingest ceiling, strict on the `minimal` axis only, and the bisection pinned without a runtime. |
| `src/sync_peer.rs`, `src/sync_peer/fixture.rs` | The sync peer family (#130): its names from `for_each_sync_peer_rule!`, run through the ingest dispatcher's opener, each rule handed a `WorkerdSyncFixture` over one ingest fixture's log. Its peer is a `RemoteSyncPeer` whose every pull and push is a real `worker::Request` to `serve_sync_request`, read back through `class_for`; only the socket is left out. Routed `/sync-peer-rules` and `/sync-peer-rule/<name>`. |
| `src/object/syncing.rs`, `src/sync_mount.rs` | Two sync mounts over one log, each mounted as an application mounts it: the object's own unprefixed log, migrated on each request, served by `happenstance_cloudflare::sync_http::serve_sync_request`. `/sync/pull` and `/sync/push` declare `PeerLimits::minimum`; `/sync-wide/pull` and `/sync-wide/push` declare `sync_mount::wide_limits` (the adapter's 1,024 events a call and 4 MiB of payload), the only limits under which a push can carry more than Cloudflare's 262,144 tags a call (VT-36). `sync_mount.rs` is the one definition the object and the native round trip both read. And `/sync-reset`, which empties the object so the next request answers under a new identity. |
| `test/sync-peer.test.ts` | One `it()` per sync rule, each on its own object; every rule must answer `ran`. And the mounted routes' refusals: a `GET` (405), an unknown sync path (404), an empty `POST` (400). |
| `tests/sqlite_round_trip/` | The native half (#130): `http.rs`, an `Exchange` over `hyper` with a timeout per round trip, a capped reply and every failure classed; `main.rs`, five live tests (byte-identical both ways, a replay that changes nothing, a reset that stops the edge, a refused token that is `Stop`, write groups kept through the object) and five offline ones (a timeout and a refused connection, both `Transient`; each platform miss `Transient` and the object's own 404 `Stop`; and the bounded retry); `tags_split.rs`, VT-36's live test (the runner's push over the tags-per-call ceiling refused by the object's ingest through `/sync-wide/`, by its own `tags per batch limit` text, then halved and landed whole, driven step by step so an object reset is never retried) and three offline ones (the scenario sized from the fixture's declarations, its envelope within the wide mount's body cap and over `/sync/`'s, and the step retry that never retries a refusal). |
| `round-trip.sh` | Runs the live tests against one Worker: every listed test executed and passed, none left ignored, and a floor under the list. |
| `test/limits.test.ts`, `test/platform-miss.test.ts` | The probe, and what the deployed leg retries. |
| `deployed.mjs` | The deployed leg's runner: all five families, each strict. |
| `ingest-ceiling.mjs` | The ingest ceiling's bisection, shared by the local test and the deployed script. One object per attempt, because a call near the top can trap the object. |
| `deployed-ingest.mjs` | The deployed leg's ingest ceiling and D7 census. Record-only. |
| `deployed-restart.mjs` | The deployed leg's hibernation cells, over `wss://`, and its idle cells. Record-only. |
| `deployed-remint.mjs` | The deployed leg's bookmark-restore cells for `remint_identity`. Asserted when the restore runs, recorded when it cannot. |

### Why the entry point is JavaScript

A failing rule panics. Under `panic = "abort"` the panic traps the wasm instance
inside a microtask, and the promise the request is waiting on never settles. A
Rust entry point shares that instance with the object, so it dies too and the
request hangs until the runtime cancels it. To avoid that, `relay_panics` in
`src/object.rs` passes the panic message to `globalThis.__harnessPanic` before
the trap. `worker.mjs` races each object request against that relay, so a failing
rule rejects immediately with its assertion text. The next new object then runs
on a fresh instance; an object built before the panic is dead, and calling it
ends local `workerd`. Left to itself, `worker` 0.10 answers a panic by ending the
whole isolate, which locally exits `workerd`, so `relay_panics` replaces its panic
hook and its abort handler.

### The token

On a deployed Worker the router refuses every request unless `HARNESS_TOKEN` is
set and the request sends it as a bearer token. The CI job mints a new token for
each run and passes it with `wrangler deploy --var`, so the code and the token
arrive in one deploy. A `wrangler secret put` after the deploy did not reach the
Worker within a minute on the first run. The job deletes the Worker at the end.

## What it discharges, and what it does not

Of the exclusions ADR-0023 lists for the shim, this harness runs the rules inside
an isolate, behind the I/O gate, and under the platform's SQLite limits.

A testkit rule runs inside a single request, and `REOPEN` is a fresh storage
handle, as it is on the shim. Eviction and hibernation are exercised by the
rules in `src/restart.rs` instead, phased across two requests with the restart
between them:

- **evicted**: `evictDurableObject` from the runner between the halves, for the
  adapter and for three wrong stores. `instance-log` keeps its log in the
  object instance. `fresh-high-water` keeps its events in the adapter but
  caches the high-water position in the instance, answers `head()` from it, and
  skips the conflict check for a condition at or above it. `mints-per-open`
  keeps its events in the adapter but mints its store identity per instance and
  stamps it on every event it reads, so events come back under new `EventId`s.
  Each must fail exactly the (rule, check) pairs `/restart/registry` lists, and
  the run prints `mutant rejections observed: N of N`. Two more wrong stores
  live in the host tests only (`src/restart/tests/stores.rs`), for the two
  checks no in-object store reaches: one that refuses every conditional append,
  and one that loses an old event after a reopen while still assigning fresh
  positions. A host test asserts that every check is some wrong store's verdict.
- **control**: the same cells with nothing between the halves. Every store
  passes every rule, so a wrong store's rejection above shows the rule ran
  across the restart and depended on it.
- **hibernated**: the adapter only. A hibernatable WebSocket is held open, the
  object is left alone past `workerd`'s 10-second inactivity timer, and a
  message on the socket wakes a new instance. The after-half requires the
  socket to have been restored.

Each construction of the object mints an incarnation nonce, and an after-half
told to expect a restart refuses with `409` if the before-half's instance
answers it, so no cell passes over a restart that did not happen. The runner
also checks that the wasm instance did *not* change: locally a restart tears
down the object and keeps the module instance, so a changed one means a trap.
The same fact is the limit of the local runs: state in the isolate's globals
survives a local restart, so a store that cached its high-water mark in a
`static` (the variant issue #262 itself describes) would pass here, and is not
built. The deployed leg runs the hibernation cells again over `wss://`,
record-only, because nothing pinned here documents Cloudflare's timing, and it
runs no wrong stores.

`test/idle.test.ts` asks the question the other way round: does holding the
adapter keep an idle object alive? An object holding a store, and one holding a
read stream it has opened and advanced by one event, are each left alone. At
12 s a new instance answers, so `workerd`'s 10-second timer evicted them; at
8 s the arming instance answers, and the held stream then yields every event it
had left, so what was parked was live. The positive control is the same hold
plus a pending `setInterval` set by `worker.mjs`, the kind of timer a
write-behind store would keep. It is not evicted at 12 s, which is what shows
the measurement can tell an object with something pending from one holding
only memory. The hold itself is one future the object owns and polls by hand,
because `read` borrows the store and a struct cannot hold both without
referring to itself. The deployed leg records the same cells and asserts
nothing, because nothing pinned here states when Cloudflare evicts an object
that holds no hibernatable socket.

`test/conformance-cold.test.ts` also runs the whole family on an object that
was primed (every log a rule may open migrated, each identity minted) and then
evicted. Each rule still runs inside one instance, so this is the weaker
evidence; what it adds is every rule against logs a previous instance created.

`remint_identity` is run across a real bookmark restore (#298), on the
deployed object only. Per cell, the object appends two events, the runner
takes a bookmark (`getCurrentBookmark`), the object appends two more and hands
the runner a ledger of all four, and the runner restores the bookmark
(`onNextSessionRestoreBookmark`, then `ctx.abort()`). On the next instance the
object checks that exactly the first two events remain under their old
`EventId`s, re-mints or does not, appends three more, and judges what it
yields against the ledger. The re-mint cell passes when no `EventId` names a
different event than it did before the restore and a lost position was handed
out again, so the restore did roll the position counter back. The control
skips the re-mint and passes when an `EventId` is reissued, which is the
hazard the re-mint exists for. Locally it cannot run: the `workerd` that
`package-lock.json` pins answers `getCurrentBookmark` with an all-zero bookmark
and refuses the restore with "does not implement point-in-time recovery".
`test/remint.test.ts` pins that refusal, and the two an after-half owes the
deployed run: across no restart, and across an eviction that restored nothing.
The deployed cells are asserted when the restore runs and recorded when it
cannot: a cell that observed the restore and failed the judge fails the step,
while a cell that could not run, or whose restore or restart never landed, only
warns, for the hibernation cells' reason.

The sync peer family (#130) runs inside the object, so its client cannot reach
the object over a socket: each rule's requests are real `worker::Request`s
handed to the same handler `/sync/pull` and `/sync/push` serve, and only the
network between them is missing. The SQLite round trip is what crosses it,
from a native process through the Worker's router to the object, locally under
`wrangler dev` and on the deployed Worker. A reset there is `/sync-reset`,
which empties the object; the next request migrates a fresh log under a new
`StoreId`, and the runner's edge stops on it (SY-34, ADR-0104). That is a
reset to nothing, not a restore to an earlier bookmark, which is
`remint_identity`'s subject above and not this one's.

It does not reach the memory ceiling.
